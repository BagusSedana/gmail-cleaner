use crate::error::AppError;
use crate::gmail::{map_limit, EmailMeta, GmailApi};
use crate::logs::{list_logs, read_trash_log, write_trash_log, LogSummary};
use crate::query::{build_query, Filters};
use crate::store::SecretStore;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct LoginState {
    pub running: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct JobSnapshot {
    pub id: u64,
    #[serde(rename = "type")]
    pub job_type: String,
    pub total: usize,
    pub done: usize,
    pub status: String,
    pub error: Option<String>,
    #[serde(rename = "logFile")]
    pub log_file: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StatusResponse {
    pub credentials: bool,
    #[serde(rename = "loggedIn")]
    pub logged_in: bool,
    pub login: LoginState,
    pub job: Option<JobSnapshot>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PreviewResponse {
    pub query: String,
    pub count: usize,
    pub sample: Vec<EmailMeta>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobResponse {
    pub job: JobSnapshot,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogsResponse {
    pub logs: Vec<LogSummary>,
}

pub type ProgressSink = Arc<dyn Fn(&JobSnapshot) + Send + Sync>;

pub trait GmailFactory: Send + Sync {
    fn build(&self) -> Result<Arc<dyn GmailApi>, AppError>;
}

pub struct CleanerService {
    store: Arc<dyn SecretStore>,
    gmail_factory: Arc<dyn GmailFactory>,
    log_dir: PathBuf,
    concurrency: usize,
    progress_sink: ProgressSink,
    login_state: Arc<Mutex<LoginState>>,
    job: Arc<Mutex<Option<JobSnapshot>>>,
    start_lock: tokio::sync::Mutex<()>,
    next_job_id: AtomicU64,
}

impl CleanerService {
    pub fn new(
        store: Arc<dyn SecretStore>,
        gmail_factory: Arc<dyn GmailFactory>,
        log_dir: PathBuf,
        concurrency: usize,
        progress_sink: ProgressSink,
    ) -> Self {
        Self {
            store,
            gmail_factory,
            log_dir,
            concurrency: concurrency.max(1),
            progress_sink,
            login_state: Arc::new(Mutex::new(LoginState::default())),
            job: Arc::new(Mutex::new(None)),
            start_lock: tokio::sync::Mutex::new(()),
            next_job_id: AtomicU64::new(1),
        }
    }

    pub fn set_login_state(&self, state: LoginState) {
        *self.login_state.lock().unwrap() = state;
    }

    pub fn login_state(&self) -> LoginState {
        self.login_state.lock().unwrap().clone()
    }

    pub fn is_job_running(&self) -> Option<(usize, usize)> {
        let guard = self.job.lock().unwrap();
        guard
            .as_ref()
            .filter(|j| j.status == "running")
            .map(|j| (j.done, j.total))
    }

    fn ensure_idle(&self) -> Result<(), AppError> {
        if self.is_job_running().is_some() {
            return Err(AppError::conflict(
                "Masih ada proses yang jalan. Tunggu selesai dulu.",
            ));
        }
        Ok(())
    }

    pub fn status(&self) -> Result<StatusResponse, AppError> {
        let credentials = self.store.load_client()?.is_some();
        let logged_in = self.store.load_token()?.is_some();
        let login = self.login_state();
        let job = self.job.lock().unwrap().clone();
        Ok(StatusResponse {
            credentials,
            logged_in,
            login,
            job,
        })
    }

    pub async fn preview(
        &self,
        filters: Filters,
        show: Option<usize>,
    ) -> Result<PreviewResponse, AppError> {
        let query = build_query(&filters)?;
        let show = show.unwrap_or(20).clamp(1, 100);
        let gmail = self.gmail_factory.build()?;
        let ids = gmail.list_ids(&query).await?;
        let count = ids.len();
        let slice: Vec<String> = ids.into_iter().take(show).collect();
        let gmail_for_meta = gmail.clone();
        let sample = map_limit(slice, self.concurrency, move |id| {
            let g = gmail_for_meta.clone();
            async move { g.get_meta(&id).await }
        })
        .await?;
        Ok(PreviewResponse {
            query,
            count,
            sample,
        })
    }

    fn spawn_job(
        &self,
        job_type: &'static str,
        ids: Vec<String>,
        log_file: String,
        gmail: Arc<dyn GmailApi>,
    ) -> Result<JobSnapshot, AppError> {
        let snapshot = {
            let mut guard = self.job.lock().unwrap();
            if guard.as_ref().is_some_and(|j| j.status == "running") {
                return Err(AppError::conflict(
                    "Masih ada proses yang jalan. Tunggu selesai dulu.",
                ));
            }
            let id = self.next_job_id.fetch_add(1, Ordering::SeqCst);
            let snap = JobSnapshot {
                id,
                job_type: job_type.to_owned(),
                total: ids.len(),
                done: 0,
                status: "running".to_owned(),
                error: None,
                log_file,
            };
            *guard = Some(snap.clone());
            snap
        };

        (self.progress_sink)(&snapshot);

        let job_arc = self.job.clone();
        let sink = self.progress_sink.clone();
        let concurrency = self.concurrency;
        let is_trash = job_type == "trash";

        tokio::spawn(async move {
            let job_for_tick = job_arc.clone();
            let sink_for_tick = sink.clone();
            let result = map_limit(ids, concurrency, move |msg_id| {
                let g = gmail.clone();
                let job_for_tick = job_for_tick.clone();
                let sink_for_tick = sink_for_tick.clone();
                async move {
                    if is_trash {
                        g.trash(&msg_id).await?;
                    } else {
                        g.untrash(&msg_id).await?;
                    }
                    let snap = {
                        let mut guard = job_for_tick.lock().unwrap();
                        if let Some(j) = guard.as_mut() {
                            j.done += 1;
                            Some(j.clone())
                        } else {
                            None
                        }
                    };
                    if let Some(s) = snap {
                        sink_for_tick(&s);
                    }
                    Ok(())
                }
            })
            .await;

            let final_snap = {
                let mut guard = job_arc.lock().unwrap();
                if let Some(j) = guard.as_mut() {
                    match result {
                        Ok(_) => {
                            j.status = "done".to_owned();
                            j.error = None;
                        }
                        Err(err) => {
                            j.status = "error".to_owned();
                            j.error = Some(err.error);
                        }
                    }
                    Some(j.clone())
                } else {
                    None
                }
            };
            if let Some(s) = final_snap {
                sink(&s);
            }
        });

        Ok(snapshot)
    }

    pub async fn start_trash(
        &self,
        filters: Filters,
        limit: Option<usize>,
        confirm: String,
    ) -> Result<JobResponse, AppError> {
        let _start_guard = self.start_lock.try_lock().map_err(|_| {
            AppError::conflict("Masih ada proses yang jalan. Tunggu selesai dulu.")
        })?;
        self.ensure_idle()?;
        let query = build_query(&filters)?;
        let gmail = self.gmail_factory.build()?;
        let mut ids = gmail.list_ids(&query).await?;
        if let Some(lim) = limit.filter(|&n| n > 0) {
            ids.truncate(lim);
        }
        if ids.is_empty() {
            return Err(AppError::bad_request("Nggak ada email yang cocok."));
        }
        // Hitung ulang di Rust: kalau jumlahnya beda dari yang diketik, batal tanpa buang apa pun.
        if confirm.trim() != ids.len().to_string() {
            return Err(AppError::count_mismatch(
                format!(
                    "Jumlah email sekarang {}, beda sama angka yang kamu ketik. Cek preview lagi ya.",
                    ids.len()
                ),
                ids.len(),
            ));
        }

        let log_file = write_trash_log(&self.log_dir, &query, &ids)?;
        let job = self.spawn_job("trash", ids, log_file, gmail)?;
        Ok(JobResponse { job })
    }

    pub async fn start_restore(&self, file: String) -> Result<JobResponse, AppError> {
        let _start_guard = self.start_lock.try_lock().map_err(|_| {
            AppError::conflict("Masih ada proses yang jalan. Tunggu selesai dulu.")
        })?;
        self.ensure_idle()?;
        let parsed = read_trash_log(&self.log_dir, &file)?;
        let gmail = self.gmail_factory.build()?;
        let job = self.spawn_job("restore", parsed.ids, file, gmail)?;
        Ok(JobResponse { job })
    }

    pub fn list_logs(&self) -> Result<LogsResponse, AppError> {
        Ok(LogsResponse {
            logs: list_logs(&self.log_dir)?,
        })
    }

    pub fn clear_credentials(&self, include_client: bool) -> Result<(), AppError> {
        let _start_guard = self.start_lock.try_lock().map_err(|_| {
            AppError::conflict("Masih ada proses yang jalan. Tunggu selesai dulu.")
        })?;
        self.ensure_idle()?;
        self.store.delete_token()?;
        if include_client {
            self.store.delete_client()?;
        }
        self.set_login_state(LoginState::default());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{MemSecretStore, OAuthClient, StoredToken};
    use async_trait::async_trait;
    use std::sync::Mutex;
    use tempfile::tempdir;
    use tokio::sync::Notify;

    struct FakeGmail {
        ids: Vec<String>,
        trashed: Mutex<Vec<String>>,
        untrashed: Mutex<Vec<String>>,
        fail_on_trash: Option<String>,
        gate: Option<Arc<Notify>>,
        list_started: Option<Arc<Notify>>,
        list_gate: Option<Arc<Notify>>,
    }

    impl FakeGmail {
        fn new(ids: Vec<&str>) -> Self {
            Self {
                ids: ids.into_iter().map(ToOwned::to_owned).collect(),
                trashed: Mutex::new(Vec::new()),
                untrashed: Mutex::new(Vec::new()),
                fail_on_trash: None,
                gate: None,
                list_started: None,
                list_gate: None,
            }
        }
    }

    #[async_trait]
    impl GmailApi for FakeGmail {
        async fn list_ids(&self, _query: &str) -> Result<Vec<String>, AppError> {
            if let Some(ref started) = self.list_started {
                started.notify_one();
            }
            if let Some(ref gate) = self.list_gate {
                gate.notified().await;
            }
            Ok(self.ids.clone())
        }

        async fn get_meta(&self, id: &str) -> Result<EmailMeta, AppError> {
            Ok(EmailMeta {
                id: id.into(),
                from: format!("{id}@x.com"),
                subject: "s".into(),
                date: "2020-01-01".into(),
            })
        }

        async fn trash(&self, id: &str) -> Result<(), AppError> {
            if let Some(ref gate) = self.gate {
                gate.notified().await;
            }
            if self.fail_on_trash.as_deref() == Some(id) {
                return Err(AppError::bad_request("simulated fail"));
            }
            self.trashed.lock().unwrap().push(id.to_owned());
            Ok(())
        }

        async fn untrash(&self, id: &str) -> Result<(), AppError> {
            self.untrashed.lock().unwrap().push(id.to_owned());
            Ok(())
        }
    }

    struct StaticFactory(Arc<FakeGmail>);
    impl GmailFactory for StaticFactory {
        fn build(&self) -> Result<Arc<dyn GmailApi>, AppError> {
            Ok(self.0.clone())
        }
    }

    fn setup(gmail: Arc<FakeGmail>) -> (CleanerService, tempfile::TempDir, Arc<Mutex<Vec<JobSnapshot>>>) {
        let dir = tempdir().unwrap();
        let store = Arc::new(MemSecretStore::default());
        store
            .save_client(&OAuthClient {
                client_id: "cid".into(),
                client_secret: "sec".into(),
            })
            .unwrap();
        store
            .save_token(&StoredToken {
                access_token: "at".into(),
                refresh_token: Some("rt".into()),
                expires_at: i64::MAX / 2,
            })
            .unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev_bg = events.clone();
        let svc = CleanerService::new(
            store,
            Arc::new(StaticFactory(gmail)),
            dir.path().to_path_buf(),
            5,
            Arc::new(move |snap| ev_bg.lock().unwrap().push(snap.clone())),
        );
        (svc, dir, events)
    }

    async fn wait_job(svc: &CleanerService) -> JobSnapshot {
        for _ in 0..100 {
            if let Some(job) = svc.status().unwrap().job {
                if job.status != "running" {
                    return job;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("job did not finish");
    }

    #[tokio::test]
    async fn preview_returns_protected_query_count_and_clamped_sample() {
        let gmail = Arc::new(FakeGmail::new(vec!["a", "b", "c"]));
        let (svc, _dir, _) = setup(gmail);
        let r = svc
            .preview(
                Filters {
                    older_than: Some("5y".into()),
                    ..Default::default()
                },
                Some(2),
            )
            .await
            .unwrap();
        assert_eq!(r.count, 3);
        assert_eq!(r.sample.len(), 2);
        assert!(r.query.ends_with("older_than:5y -is:starred -is:important"));

        assert!(svc.preview(Filters::default(), Some(20)).await.is_err());
    }

    #[tokio::test]
    async fn trash_rejects_confirm_mismatch_with_count_and_does_not_trash_or_write_log() {
        let gmail = Arc::new(FakeGmail::new(vec!["a", "b", "c"]));
        let (svc, _dir, _) = setup(gmail.clone());
        let err = svc
            .start_trash(
                Filters {
                    older_than: Some("5y".into()),
                    ..Default::default()
                },
                None,
                "99".into(),
            )
            .await
            .unwrap_err();
        assert_eq!(err.count, Some(3));
        assert!(gmail.trashed.lock().unwrap().is_empty());
        assert!(svc.list_logs().unwrap().logs.is_empty());
    }

    #[tokio::test]
    async fn trash_with_limit_writes_log_trashes_subset_and_restore_untrashes_same_ids() {
        let gmail = Arc::new(FakeGmail::new(vec!["a", "b", "c"]));
        let (svc, _dir, events) = setup(gmail.clone());
        let resp = svc
            .start_trash(
                Filters {
                    older_than: Some("5y".into()),
                    ..Default::default()
                },
                Some(2),
                "2".into(),
            )
            .await
            .unwrap();
        let done_job = wait_job(&svc).await;
        assert_eq!(done_job.status, "done");
        assert_eq!(done_job.done, 2);
        assert!(!events.lock().unwrap().is_empty());

        let mut trashed = gmail.trashed.lock().unwrap().clone();
        trashed.sort();
        assert_eq!(trashed, vec!["a", "b"]);

        let logs = svc.list_logs().unwrap().logs;
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].file, resp.job.log_file);
        assert_eq!(logs[0].count, 2);

        svc.start_restore(logs[0].file.clone()).await.unwrap();
        let restored = wait_job(&svc).await;
        assert_eq!(restored.status, "done");
        let mut untrashed = gmail.untrashed.lock().unwrap().clone();
        untrashed.sort();
        assert_eq!(untrashed, vec!["a", "b"]);
    }

    #[tokio::test]
    async fn rejects_concurrent_job_and_clear_credentials_while_running() {
        let gate = Arc::new(Notify::new());
        let mut fg = FakeGmail::new(vec!["a"]);
        fg.gate = Some(gate.clone());
        let gmail = Arc::new(fg);
        let (svc, _dir, _) = setup(gmail);

        svc.start_trash(
            Filters {
                older_than: Some("5y".into()),
                ..Default::default()
            },
            None,
            "1".into(),
        )
        .await
        .unwrap();

        assert!(svc.is_job_running().is_some());
        assert!(svc
            .start_trash(
                Filters {
                    older_than: Some("5y".into()),
                    ..Default::default()
                },
                None,
                "1".into(),
            )
            .await
            .is_err());
        assert!(svc.clear_credentials(false).is_err());

        gate.notify_one();
        let job = wait_job(&svc).await;
        assert_eq!(job.status, "done");
        assert!(svc.is_job_running().is_none());
        svc.clear_credentials(false).unwrap();
        assert!(!svc.status().unwrap().logged_in);
        assert!(svc.status().unwrap().credentials);
    }

    #[tokio::test]
    async fn partial_trash_failure_marks_job_error_and_preserves_log() {
        let mut fg = FakeGmail::new(vec!["a", "b"]);
        fg.fail_on_trash = Some("b".into());
        let gmail = Arc::new(fg);
        let (svc, dir, _) = setup(gmail);

        let dir_path = dir.path().to_path_buf();
        let svc = CleanerService::new(
            svc.store.clone(),
            svc.gmail_factory.clone(),
            dir_path,
            1, // sequential so "a" completes before "b" fails deterministically
            Arc::new(|_| {}),
        );

        let resp = svc
            .start_trash(
                Filters {
                    older_than: Some("5y".into()),
                    ..Default::default()
                },
                None,
                "2".into(),
            )
            .await
            .unwrap();
        let job = wait_job(&svc).await;
        assert_eq!(job.status, "error");
        assert_eq!(job.done, 1);
        assert!(job.error.is_some());
        let logs = svc.list_logs().unwrap().logs;
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].file, resp.job.log_file);
        assert_eq!(logs[0].count, 2);
    }

    #[tokio::test]
    async fn concurrent_start_trash_during_list_ids_is_rejected_without_orphan_log() {
        let list_started = Arc::new(Notify::new());
        let list_gate = Arc::new(Notify::new());
        let mut fg = FakeGmail::new(vec!["a"]);
        fg.list_started = Some(list_started.clone());
        fg.list_gate = Some(list_gate.clone());
        let gmail = Arc::new(fg);
        let (svc, _dir, _) = setup(gmail);
        let svc = Arc::new(svc);

        let svc1 = svc.clone();
        let first = tokio::spawn(async move {
            svc1.start_trash(
                Filters {
                    older_than: Some("5y".into()),
                    ..Default::default()
                },
                None,
                "1".into(),
            )
            .await
        });

        list_started.notified().await;

        // Second start_trash while first is still awaiting list_ids must fail immediately
        let second = tokio::time::timeout(
            std::time::Duration::from_millis(200),
            svc.start_trash(
                Filters {
                    older_than: Some("5y".into()),
                    ..Default::default()
                },
                None,
                "1".into(),
            ),
        )
        .await
        .expect("second start_trash should reject immediately instead of blocking on list_ids");
        assert!(second.is_err());

        list_gate.notify_one();
        first.await.unwrap().unwrap();
        let done = wait_job(&svc).await;
        assert_eq!(done.status, "done");
        assert_eq!(svc.list_logs().unwrap().logs.len(), 1);
    }
}
