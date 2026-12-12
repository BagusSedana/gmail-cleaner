use crate::auth::{parse_credentials_json, run_oauth_login, TokenManager, TOKEN_URL};
use crate::error::AppError;
use crate::gmail::{GmailApi, HttpGmailClient};
use crate::jobs::{
    CleanerService, GmailFactory, JobResponse, LoginState, LogsResponse, PreviewResponse,
    ProgressSink, RateLimiter, StatusResponse,
};
use crate::query::Filters;
use crate::store::{SecretStore, StoredToken};
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;
use url::Url;
use zeroize::Zeroizing;

const OAUTH_TIMEOUT: Duration = Duration::from_secs(300);
const CONCURRENCY: usize = 5;
const MAX_CREDENTIALS_FILE_BYTES: u64 = 1_048_576;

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

#[derive(Default)]
pub struct LoginCoordinator {
    next_id: u64,
    active_id: Option<u64>,
    cancel_tx: Option<oneshot::Sender<()>>,
    state: LoginState,
}

impl LoginCoordinator {
    pub fn begin(&mut self) -> Option<(u64, oneshot::Receiver<()>)> {
        if self.active_id.is_some() {
            return None;
        }
        self.next_id += 1;
        let id = self.next_id;
        let (tx, rx) = oneshot::channel();
        self.active_id = Some(id);
        self.cancel_tx = Some(tx);
        self.state = LoginState {
            running: true,
            error: None,
        };
        Some((id, rx))
    }

    pub fn cancel(&mut self) -> bool {
        let was_active = self.active_id.take().is_some();
        if let Some(tx) = self.cancel_tx.take() {
            let _ = tx.send(());
        }
        if was_active {
            self.state = LoginState {
                running: false,
                error: None,
            };
        }
        was_active
    }

    pub fn reset_idle(&mut self) {
        self.cancel();
        self.state = LoginState::default();
    }

    pub fn finish(
        &mut self,
        id: u64,
        result: Result<StoredToken, AppError>,
        store: &dyn SecretStore,
    ) {
        // Jika login ini sudah dibatalkan atau terganti login baru, abaikan total.
        if self.active_id != Some(id) {
            return;
        }
        self.active_id = None;
        self.cancel_tx = None;
        match result {
            Ok(token) => match store.save_token(&token) {
                Ok(()) => {
                    self.state = LoginState {
                        running: false,
                        error: None,
                    };
                }
                Err(err) => {
                    self.state = LoginState {
                        running: false,
                        error: Some(err.error),
                    };
                }
            },
            Err(err) => {
                self.state = LoginState {
                    running: false,
                    error: Some(err.error),
                };
            }
        }
    }

    pub fn state(&self) -> LoginState {
        self.state.clone()
    }
}

struct ImportGuard {
    flag: Arc<AtomicBool>,
}

impl ImportGuard {
    fn acquire(flag: &Arc<AtomicBool>) -> Result<Self, AppError> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| AppError::conflict("Dialog pilih credentials.json sudah terbuka."))?;
        Ok(Self { flag: flag.clone() })
    }
}

impl Drop for ImportGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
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
    pub login: Arc<Mutex<LoginCoordinator>>,
    pub login_limiter: RateLimiter,
    pub ui_action_limiter: RateLimiter,
    pub import_in_progress: Arc<AtomicBool>,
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
            login: Arc::new(Mutex::new(LoginCoordinator::default())),
            login_limiter: RateLimiter::new(10, Duration::from_secs(60)),
            ui_action_limiter: RateLimiter::new(20, Duration::from_secs(60)),
            import_in_progress: Arc::new(AtomicBool::new(false)),
            close_prompt_open: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub fn unwrap_filters(filters: Option<Filters>) -> Filters {
    filters.unwrap_or_default()
}

pub fn validate_external_url(raw: &str) -> Result<Url, AppError> {
    let url = Url::parse(raw.trim())
        .map_err(|_| AppError::bad_request("URL eksternal tidak valid."))?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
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

pub fn read_and_save_credentials_file(store: &dyn SecretStore, path: &Path) -> Result<(), AppError> {
    // Bounded read (tanpa TOCTOU) + otomatis zeroize isi file mentah dari RAM saat keluar scope.
    let f = std::fs::File::open(path)
        .map_err(|_| AppError::bad_request("Gagal membaca file credentials.json."))?;
    let mut raw_bytes = Zeroizing::new(Vec::new());
    let n = f
        .take(MAX_CREDENTIALS_FILE_BYTES + 1)
        .read_to_end(&mut raw_bytes)
        .map_err(|_| AppError::bad_request("Gagal membaca file credentials.json."))?;
    if n as u64 > MAX_CREDENTIALS_FILE_BYTES {
        return Err(AppError::bad_request(
            "File credentials.json kebesaran (maksimal 1 MB).",
        ));
    }
    let raw = Zeroizing::new(
        String::from_utf8(std::mem::take(&mut *raw_bytes))
            .map_err(|_| AppError::bad_request("File credentials.json bukan teks UTF-8 valid."))?,
    );
    save_imported_credentials(store, &raw)
}

#[tauri::command]
pub fn get_status(state: State<'_, AppState>) -> Result<StatusResponse, AppError> {
    let mut status = state.service.status()?;
    status.login = state.login.lock().unwrap().state();
    Ok(status)
}

#[tauri::command]
pub async fn import_credentials(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ImportResponse, AppError> {
    if !state.ui_action_limiter.allow() {
        return Err(AppError::conflict(
            "Terlalu banyak permintaan. Tunggu sebentar lalu coba lagi.",
        ));
    }
    let _guard = ImportGuard::acquire(&state.import_in_progress)?;
    if state.service.is_job_running().is_some() {
        return Err(AppError::conflict(
            "Masih ada proses yang jalan. Tunggu selesai dulu.",
        ));
    }
    if state.login.lock().unwrap().state().running {
        return Err(AppError::conflict(
            "Proses login sedang berjalan. Batalkan login dulu sebelum mengganti credentials.",
        ));
    }

    let (tx, rx) = oneshot::channel();
    let mut picker = app
        .dialog()
        .file()
        .set_title("Pilih credentials.json dari Google Cloud")
        .add_filter("Google OAuth JSON", &["json"]);
    if let Some(window) = app.get_webview_window("main") {
        picker = picker.set_parent(&window);
    }
    picker.pick_file(move |picked| {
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

    // Re-cek state tepat sebelum menyimpan (jaga terhadap race saat dialog terbuka).
    if state.service.is_job_running().is_some() {
        return Err(AppError::conflict(
            "Masih ada proses yang jalan. Tunggu selesai dulu.",
        ));
    }
    let mut login = state.login.lock().unwrap();
    if login.state().running {
        return Err(AppError::conflict(
            "Proses login sedang berjalan. Batalkan login dulu sebelum mengganti credentials.",
        ));
    }
    read_and_save_credentials_file(state.store.as_ref(), &path)?;
    login.reset_idle();
    state.service.set_login_state(login.state());
    Ok(ImportResponse { imported: true })
}

#[tauri::command]
pub fn clear_credentials(
    include_client: bool,
    state: State<'_, AppState>,
) -> Result<ClearResponse, AppError> {
    let mut login = state.login.lock().unwrap();
    state.service.clear_credentials(include_client)?;
    login.reset_idle();
    state.service.set_login_state(login.state());
    Ok(ClearResponse { cleared: true })
}

#[tauri::command]
pub fn start_login(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<LoginStartResponse, AppError> {
    if !state.login_limiter.allow() {
        return Err(AppError::conflict(
            "Terlalu banyak percobaan login. Tunggu sebentar lalu coba lagi.",
        ));
    }
    let (login_id, cancel_rx, client) = {
        let mut login = state.login.lock().unwrap();
        if login.state().running {
            return Ok(LoginStartResponse { started: true });
        }
        let client = state.store.load_client()?.ok_or_else(|| {
            AppError::bad_request("Belum ada credentials.json. Pilih credentials.json dulu.")
        })?;
        let Some((id, rx)) = login.begin() else {
            return Ok(LoginStartResponse { started: true });
        };
        state.service.set_login_state(login.state());
        (id, rx, client)
    };

    let http = state.http.clone();
    let store = state.store.clone();
    let service = state.service.clone();
    let login_arc = state.login.clone();

    tauri::async_runtime::spawn(async move {
        let result = run_oauth_login(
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

        let mut login = login_arc.lock().unwrap();
        login.finish(login_id, result, store.as_ref());
        service.set_login_state(login.state());
    });

    Ok(LoginStartResponse { started: true })
}

#[tauri::command]
pub fn cancel_login(state: State<'_, AppState>) -> LoginCancelResponse {
    let mut login = state.login.lock().unwrap();
    let cancelled = login.cancel();
    state.service.set_login_state(login.state());
    LoginCancelResponse { cancelled }
}

#[tauri::command]
pub async fn preview_emails(
    filters: Option<Filters>,
    show: Option<usize>,
    state: State<'_, AppState>,
) -> Result<PreviewResponse, AppError> {
    state.service.preview(unwrap_filters(filters), show).await
}

#[tauri::command]
pub async fn trash_emails(
    filters: Option<Filters>,
    limit: Option<usize>,
    confirm: String,
    state: State<'_, AppState>,
) -> Result<JobResponse, AppError> {
    state
        .service
        .start_trash(unwrap_filters(filters), limit, confirm)
        .await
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
pub fn open_external_url(
    url: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    if !state.ui_action_limiter.allow() {
        return Err(AppError::conflict(
            "Terlalu banyak permintaan membuka link. Tunggu sebentar.",
        ));
    }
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
        assert!(validate_external_url("https://github.com/BagusSedana/gmail-cleaner/../other").is_err());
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

    #[test]
    fn capabilities_restrict_webview_to_core_default_only() {
        let raw = include_str!("../capabilities/default.json");
        let parsed: serde_json::Value = serde_json::from_str(raw).unwrap();
        let perms: Vec<&str> = parsed["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(perms, vec!["core:default"]);
    }

    #[test]
    fn tauri_csp_allows_windows_ipc_and_blocks_external_hosts() {
        let raw = include_str!("../tauri.conf.json");
        let parsed: serde_json::Value = serde_json::from_str(raw).unwrap();
        let csp = parsed["app"]["security"]["csp"].as_str().unwrap();
        assert!(csp.contains("connect-src 'self' ipc: http://ipc.localhost"));
        assert!(csp.contains("object-src 'none'"));
        let win = &parsed["app"]["windows"][0];
        assert_eq!(win["devtools"], serde_json::json!(false));
        assert_eq!(win["dragDropEnabled"], serde_json::json!(false));
        assert_eq!(win["browserExtensionsEnabled"], serde_json::json!(false));
        assert_eq!(win["browserAcceleratorKeys"], serde_json::json!(false));
        assert_eq!(win["incognito"], serde_json::json!(true));
    }

    #[test]
    fn stale_cancelled_login_cannot_cancel_newer_login_or_persist_token() {
        let store = MemSecretStore::default();
        let mut coord = LoginCoordinator::default();

        let (id1, _rx1) = coord.begin().expect("first login starts");
        assert!(coord.cancel());

        let (id2, mut rx2) = coord.begin().expect("second login starts");
        assert_ne!(id1, id2);

        let stale_token = StoredToken {
            access_token: "stale-at".into(),
            refresh_token: Some("stale-rt".into()),
            expires_at: 999_999,
        };
        coord.finish(id1, Ok(stale_token), &store);

        assert_eq!(store.load_token().unwrap(), None);
        assert!(coord.state().running);
        assert!(rx2.try_recv().is_err(), "login #2 cancel channel must stay open");
    }

    #[test]
    fn cancelled_inflight_login_never_persists_token() {
        let store = MemSecretStore::default();
        let mut coord = LoginCoordinator::default();

        let (id1, _rx1) = coord.begin().expect("login starts");
        assert!(coord.cancel());

        let token = StoredToken {
            access_token: "late-at".into(),
            refresh_token: Some("late-rt".into()),
            expires_at: 999_999,
        };
        coord.finish(id1, Ok(token), &store);

        assert_eq!(store.load_token().unwrap(), None);
        assert_eq!(coord.state(), LoginState { running: false, error: None });
    }

    #[test]
    fn import_credentials_rejects_oversized_file_over_1mib() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("huge.json");
        std::fs::write(&big, vec![b'a'; 1_048_577]).unwrap();
        let store = MemSecretStore::default();
        let err = read_and_save_credentials_file(&store, &big).unwrap_err();
        assert!(err.error.contains("kebesaran"));
    }

    #[test]
    fn import_guard_rejects_concurrent_dialog_and_releases_on_drop() {
        let flag = Arc::new(AtomicBool::new(false));
        let g1 = ImportGuard::acquire(&flag).expect("first acquire succeeds");
        assert!(ImportGuard::acquire(&flag).is_err());
        drop(g1);
        assert!(ImportGuard::acquire(&flag).is_ok());
    }

    #[test]
    fn optional_filters_none_defaults_to_empty_filters() {
        let f = unwrap_filters(None);
        assert_eq!(f, Filters::default());
        assert!(crate::query::build_query(&f)
            .unwrap_err()
            .error
            .contains("minimal satu filter"));
    }
}
