use crate::error::AppError;
use crate::gmail::{map_limit, EmailMeta, GmailApi, BATCH_SIZE};
use crate::logs::{list_logs, read_trash_log, write_trash_log, LogSummary};
use crate::query::{build_query, Filters};
use crate::store::SecretStore;
use serde::Serialize;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

const MAX_CONCURRENT_PREVIEWS: usize = 2;
const PREVIEW_RATE_LIMIT: usize = 20;
const ACTION_RATE_LIMIT: usize = 10;
const RATE_WINDOW: Duration = Duration::from_secs(60);

pub struct RateLimiter {
    max_hits: usize,
    window: Duration,
    hits: Mutex<VecDeque<Instant>>,
}

impl RateLimiter {
    pub fn new(max_hits: usize, window: Duration) -> Self {
        Self {
            max_hits: max_hits.max(1),
            window,
            hits: Mutex::new(VecDeque::new()),
        }
    }

    pub fn allow(&self) -> bool {
        let now = Instant::now();
        let mut guard = self.hits.lock().unwrap();
        while guard
            .front()
            .is_some_and(|&t| now.saturating_duration_since(t) >= self.window)
        {
            guard.pop_front();
        }
        if guard.len() >= self.max_hits {
            return false;
        }
        guard.push_back(now);
        true
    }
}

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
    batch_size: usize,
    progress_sink: ProgressSink,
    login_state: Arc<Mutex<LoginState>>,
    job: Arc<Mutex<Option<JobSnapshot>>>,
    start_lock: tokio::sync::Mutex<()>,
    preview_sem: Semaphore,
    preview_limiter: RateLimiter,
    action_limiter: RateLimiter,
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
        Self::with_batch_size(store, gmail_factory, log_dir, concurrency, BATCH_SIZE, progress_sink)
    }

    pub fn with_batch_size(
        store: Arc<dyn SecretStore>,
        gmail_factory: Arc<dyn GmailFactory>,
        log_dir: PathBuf,
        concurrency: usize,
        batch_size: usize,
        progress_sink: ProgressSink,
    ) -> Self {
        Self {
            store,
            gmail_factory,
            log_dir,
            concurrency: concurrency.max(1),
            batch_size: batch_size.clamp(1, BATCH_SIZE),
            progress_sink,
            login_state: Arc::new(Mutex::new(LoginState::default())),
            job: Arc::new(Mutex::new(None)),
            start_lock: tokio::sync::Mutex::new(()),
            preview_sem: Semaphore::new(MAX_CONCURRENT_PREVIEWS),
            preview_limiter: RateLimiter::new(PREVIEW_RATE_LIMIT, RATE_WINDOW),
            action_limiter: RateLimiter::new(ACTION_RATE_LIMIT, RATE_WINDOW),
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
        if !self.preview_limiter.allow() {
            return Err(AppError::conflict(
                "Terlalu banyak permintaan preview. Tunggu sebentar lalu coba lagi.",
            ));
        }
        let _preview_permit = self.preview_sem.try_acquire().map_err(|_| {
            AppError::conflict("Terlalu banyak preview berjalan bersamaan. Tunggu sebentar.")
        })?;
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
        let batch_size = self.batch_size;
        let is_trash = job_type == "trash";

        tokio::spawn(async move {
            let mut failed: Option<String> = None;
            for chunk in ids.chunks(batch_size) {
                let res = if is_trash {
                    gmail.trash_batch(chunk).await
                } else {
                    gmail.untrash_batch(chunk).await
                };
                match res {
                    Ok(()) => {
                        let snap = {
                            let mut guard = job_arc.lock().unwrap();
                            if let Some(j) = guard.as_mut() {
                                j.done += chunk.len();
                                Some(j.clone())
                            } else {
                                None
                            }
                        };
                        if let Some(s) = snap {
                            sink(&s);
                        }
                    }
                    Err(err) => {
                        failed = Some(err.error);
                        break;
                    }
                }
            }

            let final_snap = {
                let mut guard = job_arc.lock().unwrap();
                if let Some(j) = guard.as_mut() {
                    match failed {
                        None => {
                            j.status = "done".to_owned();
                            j.error = None;
                        }
                        Some(msg) => {
                            j.status = "error".to_owned();
                            j.error = Some(msg);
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
        if !self.action_limiter.allow() {
            return Err(AppError::conflict(
                "Terlalu banyak permintaan buang/restore. Tunggu sebentar lalu coba lagi.",
            ));
        }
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
        if !self.action_limiter.allow() {
            return Err(AppError::conflict(
                "Terlalu banyak permintaan buang/restore. Tunggu sebentar lalu coba lagi.",
            ));
        }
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
        trash_batch_sizes: Mutex<Vec<usize>>,
        untrash_batch_sizes: Mutex<Vec<usize>>,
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
                trash_batch_sizes: Mutex::new(Vec::new()),
                untrash_batch_sizes: Mutex::new(Vec::new()),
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

        async fn trash_batch(&self, ids: &[String]) -> Result<(), AppError> {
            self.trash_batch_sizes.lock().unwrap().push(ids.len());
            for id in ids {
                self.trash(id).await?;
            }
            Ok(())
        }

        async fn untrash_batch(&self, ids: &[String]) -> Result<(), AppError> {
            self.untrash_batch_sizes.lock().unwrap().push(ids.len());
            for id in ids {
                self.untrash(id).await?;
            }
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
        let svc = CleanerService::with_batch_size(
            svc.store.clone(),
            svc.gmail_factory.clone(),
            dir_path,
            1,
            1, // 1 ID per batch so batch 1 ("a") succeeds before batch 2 ("b") fails deterministically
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

    #[tokio::test]
    async fn trash_and_restore_use_batches_of_up_to_1000_ids() {
        let many: Vec<String> = (0..2500).map(|i| format!("m{i}")).collect();
        let mut fg = FakeGmail::new(vec![]);
        fg.ids = many;
        let gmail = Arc::new(fg);
        let (svc, _dir, _) = setup(gmail.clone());

        let resp = svc
            .start_trash(
                Filters {
                    older_than: Some("5y".into()),
                    ..Default::default()
                },
                None,
                "2500".into(),
            )
            .await
            .unwrap();
        let done = wait_job(&svc).await;
        assert_eq!(done.status, "done");
        assert_eq!(done.done, 2500);
        assert_eq!(*gmail.trash_batch_sizes.lock().unwrap(), vec![1000, 1000, 500]);

        svc.start_restore(resp.job.log_file).await.unwrap();
        let restored = wait_job(&svc).await;
        assert_eq!(restored.status, "done");
        assert_eq!(restored.done, 2500);
        assert_eq!(*gmail.untrash_batch_sizes.lock().unwrap(), vec![1000, 1000, 500]);
    }

    #[test]
    fn rate_limiter_blocks_excess_calls_and_recovers_after_window() {
        let limiter = RateLimiter::new(2, Duration::from_millis(40));
        assert!(limiter.allow());
        assert!(limiter.allow());
        assert!(!limiter.allow());
        std::thread::sleep(Duration::from_millis(50));
        assert!(limiter.allow());
    }

    #[tokio::test]
    async fn preview_rejects_excess_concurrent_requests() {
        let gate = Arc::new(Notify::new());
        let mut fg = FakeGmail::new(vec!["a1"]);
        fg.list_gate = Some(gate.clone());
        let gmail = Arc::new(fg);
        let (svc, _dir, _) = setup(gmail);
        let svc = Arc::new(svc);

        let f = || Filters {
            older_than: Some("5y".into()),
            ..Default::default()
        };
        let p1 = tokio::spawn({
            let s = svc.clone();
            async move { s.preview(f(), Some(5)).await }
        });
        let p2 = tokio::spawn({
            let s = svc.clone();
            async move { s.preview(f(), Some(5)).await }
        });
        tokio::time::sleep(Duration::from_millis(25)).await;

        // 3rd simultaneous preview must be rejected immediately
        let third = svc.preview(f(), Some(5)).await;
        assert!(third.is_err());

        gate.notify_waiters();
        assert!(p1.await.unwrap().is_ok());
        assert!(p2.await.unwrap().is_ok());
    }
}
