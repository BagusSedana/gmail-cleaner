use crate::auth::{parse_credentials_json, run_oauth_login, TokenManager, TOKEN_URL};
use crate::error::AppError;
use crate::gmail::{GmailApi, HttpGmailClient};
use crate::jobs::{
    CleanerService, GmailFactory, JobResponse, LoginState, LogsResponse, PreviewResponse,
    ProgressSink, StatusResponse,
};
use crate::query::Filters;
use crate::store::SecretStore;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;
use url::Url;

const OAUTH_TIMEOUT: Duration = Duration::from_secs(300);
const CONCURRENCY: usize = 5;

#[derive(Debug, Clone, Serialize)]
pub struct ImportResponse {
    pub imported: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClearResponse {
    pub cleared: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoginStartResponse {
    pub started: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoginCancelResponse {
    pub cancelled: bool,
}

struct LiveGmailFactory {
    tokens: Arc<TokenManager>,
    http: reqwest::Client,
}

impl GmailFactory for LiveGmailFactory {
    fn build(&self) -> Result<Arc<dyn GmailApi>, AppError> {
        Ok(Arc::new(HttpGmailClient::new(
            self.tokens.clone(),
            self.http.clone(),
        )))
    }
}

pub struct AppState {
    pub store: Arc<dyn SecretStore>,
    pub http: reqwest::Client,
    pub service: Arc<CleanerService>,
    pub login_cancel: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    pub close_prompt_open: Arc<AtomicBool>,
}

impl AppState {
    pub fn new(
        store: Arc<dyn SecretStore>,
        http: reqwest::Client,
        log_dir: PathBuf,
        progress_sink: ProgressSink,
    ) -> Self {
        let tokens = Arc::new(TokenManager::new(store.clone(), http.clone(), TOKEN_URL));
        let factory = Arc::new(LiveGmailFactory {
            tokens,
            http: http.clone(),
        });
        let service = Arc::new(CleanerService::new(
            store.clone(),
            factory,
            log_dir,
            CONCURRENCY,
            progress_sink,
        ));
        Self {
            store,
            http,
            service,
            login_cancel: Arc::new(Mutex::new(None)),
            close_prompt_open: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub fn validate_external_url(raw: &str) -> Result<Url, AppError> {
    let url = Url::parse(raw.trim())
        .map_err(|_| AppError::bad_request("URL eksternal tidak valid."))?;
    if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
        return Err(AppError::bad_request("URL eksternal tidak diizinkan."));
    }
    let host = url.host_str().unwrap_or("");
    let path = url.path();
    let allowed = match host {
        "github.com" => {
            path == "/BagusSedana/gmail-cleaner" || path.starts_with("/BagusSedana/gmail-cleaner/")
        }
        "console.cloud.google.com" => true,
        _ => false,
    };
    if !allowed {
        return Err(AppError::bad_request("URL eksternal tidak diizinkan."));
    }
    Ok(url)
}

pub fn save_imported_credentials(store: &dyn SecretStore, raw: &str) -> Result<(), AppError> {
    let client = parse_credentials_json(raw)?;
    store.save_client(&client)?;
    // Hapus token lama supaya tidak bentrok dengan OAuth client yang baru.
    store.delete_token()?;
    Ok(())
}

#[tauri::command]
pub fn get_status(state: State<'_, AppState>) -> Result<StatusResponse, AppError> {
    state.service.status()
}

#[tauri::command]
pub async fn import_credentials(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ImportResponse, AppError> {
    if state.service.is_job_running().is_some() {
        return Err(AppError::conflict(
            "Masih ada proses yang jalan. Tunggu selesai dulu.",
        ));
    }
    if state.service.login_state().running {
        return Err(AppError::conflict(
            "Proses login sedang berjalan. Batalkan login dulu sebelum mengganti credentials.",
        ));
    }

    let (tx, rx) = oneshot::channel();
    app.dialog()
        .file()
        .set_title("Pilih credentials.json dari Google Cloud")
        .add_filter("Google OAuth JSON", &["json"])
        .pick_file(move |picked| {
            let _ = tx.send(picked);
        });

    let Some(picked) = rx
        .await
        .map_err(|_| AppError::internal("Dialog pilih file terputus."))?
    else {
        return Ok(ImportResponse { imported: false });
    };

    let path = picked
        .into_path()
        .map_err(|_| AppError::bad_request("File yang dipilih tidak dapat dibaca."))?;
    let raw = tokio::fs::read_to_string(&path)
        .await
        .map_err(|_| AppError::bad_request("Gagal membaca file credentials.json."))?;
    save_imported_credentials(state.store.as_ref(), &raw)?;
    state.service.set_login_state(LoginState::default());
    Ok(ImportResponse { imported: true })
}

#[tauri::command]
pub fn clear_credentials(
    include_client: bool,
    state: State<'_, AppState>,
) -> Result<ClearResponse, AppError> {
    if let Some(cancel) = state.login_cancel.lock().unwrap().take() {
        let _ = cancel.send(());
    }
    state.service.clear_credentials(include_client)?;
    Ok(ClearResponse { cleared: true })
}

#[tauri::command]
pub fn start_login(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<LoginStartResponse, AppError> {
    if state.service.login_state().running {
        return Ok(LoginStartResponse { started: true });
    }
    let client = state.store.load_client()?.ok_or_else(|| {
        AppError::bad_request("Belum ada credentials.json. Pilih credentials.json dulu.")
    })?;

    let (cancel_tx, cancel_rx) = oneshot::channel();
    *state.login_cancel.lock().unwrap() = Some(cancel_tx);
    state.service.set_login_state(LoginState {
        running: true,
        error: None,
    });

    let http = state.http.clone();
    let store = state.store.clone();
    let service = state.service.clone();
    let cancel_slot = state.login_cancel.clone();

    tauri::async_runtime::spawn(async move {
        let open_res = run_oauth_login(
            &http,
            &client,
            TOKEN_URL,
            move |auth_url| {
                app.opener()
                    .open_url(auth_url, None::<&str>)
                    .map_err(|e| AppError::internal(format!("Gagal membuka browser: {e}")))
            },
            cancel_rx,
            OAUTH_TIMEOUT,
        )
        .await;

        let was_cancelled = cancel_slot.lock().unwrap().take().is_none();

        match open_res {
            Ok(token) => match store.save_token(&token) {
                Ok(()) => service.set_login_state(LoginState {
                    running: false,
                    error: None,
                }),
                Err(err) => service.set_login_state(LoginState {
                    running: false,
                    error: Some(err.error),
                }),
            },
            Err(err) => service.set_login_state(LoginState {
                running: false,
                error: if was_cancelled { None } else { Some(err.error) },
            }),
        }
    });

    Ok(LoginStartResponse { started: true })
}

#[tauri::command]
pub fn cancel_login(state: State<'_, AppState>) -> LoginCancelResponse {
    let sender = state.login_cancel.lock().unwrap().take();
    if let Some(tx) = sender {
        let _ = tx.send(());
        state.service.set_login_state(LoginState {
            running: false,
            error: None,
        });
        LoginCancelResponse { cancelled: true }
    } else {
        LoginCancelResponse { cancelled: false }
    }
}

#[tauri::command]
pub async fn preview_emails(
    filters: Filters,
    show: Option<usize>,
    state: State<'_, AppState>,
) -> Result<PreviewResponse, AppError> {
    state.service.preview(filters, show).await
}

#[tauri::command]
pub async fn trash_emails(
    filters: Filters,
    limit: Option<usize>,
    confirm: String,
    state: State<'_, AppState>,
) -> Result<JobResponse, AppError> {
    state.service.start_trash(filters, limit, confirm).await
}

#[tauri::command]
pub async fn restore_emails(
    file: String,
    state: State<'_, AppState>,
) -> Result<JobResponse, AppError> {
    state.service.start_restore(file).await
}

#[tauri::command]
pub fn get_logs(state: State<'_, AppState>) -> Result<LogsResponse, AppError> {
    state.service.list_logs()
}

#[tauri::command]
pub fn open_external_url(url: String, app: AppHandle) -> Result<(), AppError> {
    let valid = validate_external_url(&url)?;
    app.opener()
        .open_url(valid.as_str(), None::<&str>)
        .map_err(|e| AppError::internal(format!("Gagal membuka browser: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{MemSecretStore, OAuthClient, StoredToken};

    #[test]
    fn open_external_url_allows_only_expected_https_targets() {
        assert!(validate_external_url("https://github.com/BagusSedana/gmail-cleaner#-faq").is_ok());
        assert!(validate_external_url(
            "https://github.com/BagusSedana/gmail-cleaner#%EF%B8%8F-setup-google-sekali-aja-10-menit"
        )
        .is_ok());
        assert!(validate_external_url("https://console.cloud.google.com/").is_ok());

        assert!(validate_external_url("http://github.com/BagusSedana/gmail-cleaner").is_err());
        assert!(validate_external_url("https://evil.example/").is_err());
        assert!(validate_external_url("https://github.com/other/repo").is_err());
        assert!(validate_external_url("https://github.com/BagusSedana/gmail-cleaner-evil").is_err());
        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("file:///C:/Windows/win.ini").is_err());
    }

    #[test]
    fn importing_new_credentials_clears_stale_token() {
        let store = MemSecretStore::default();
        store
            .save_client(&OAuthClient {
                client_id: "old-cid".into(),
                client_secret: "old-sec".into(),
            })
            .unwrap();
        store
            .save_token(&StoredToken {
                access_token: "stale-at".into(),
                refresh_token: Some("stale-rt".into()),
                expires_at: 999_999,
            })
            .unwrap();

        let raw = r#"{"installed":{"client_id":"new-cid","client_secret":"new-sec"}}"#;
        save_imported_credentials(&store, raw).unwrap();

        assert_eq!(
            store.load_client().unwrap(),
            Some(OAuthClient {
                client_id: "new-cid".into(),
                client_secret: "new-sec".into(),
            })
        );
        assert_eq!(store.load_token().unwrap(), None);
    }
}
