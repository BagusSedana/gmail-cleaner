use crate::auth::TokenManager;
use crate::error::AppError;
use async_trait::async_trait;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use url::Url;

pub const GMAIL_API_BASE: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
pub const BATCH_SIZE: usize = 1000;
const MAX_RETRIES: u32 = 6;
const MAX_LIST_PAGES: usize = 2000;

pub fn is_valid_message_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn validate_message_id(id: &str) -> Result<(), AppError> {
    if is_valid_message_id(id) {
        Ok(())
    } else {
        Err(AppError::bad_request("ID email tidak valid."))
    }
}

pub fn sanitize_gmail_error(status: u16, body: &str) -> String {
    let extracted = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| {
                    e.get("message")
                        .and_then(|m| m.as_str())
                        .or_else(|| e.as_str())
                })
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| body.to_owned());

    // Sensor nomor project Google Cloud agar tidak bocor di pesan error UI/screenshot.
    let mut out = String::with_capacity(extracted.len().min(300));
    let mut rest = extracted.as_str();
    while let Some(idx) = rest.to_ascii_lowercase().find("project_number:") {
        out.push_str(&rest[..idx]);
        out.push_str("project_number:[REDACTED]");
        let after = &rest[idx + "project_number:".len()..];
        let digits = after.bytes().take_while(|b| b.is_ascii_digit()).count();
        rest = &after[digits..];
    }
    out.push_str(rest);
    let snippet: String = out.chars().take(300).collect();
    format!("Gmail API {status}: {snippet}")
}

fn is_quota_rate_limit(status: u16, body: &str) -> bool {
    if status != 403 {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("ratelimitexceeded")
        || lower.contains("userratelimitexceeded")
        || lower.contains("quotaexceeded")
        || lower.contains("quota exceeded")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EmailMeta {
    pub id: String,
    pub from: String,
    pub subject: String,
    pub date: String,
}

#[async_trait]
pub trait GmailApi: Send + Sync {
    async fn list_ids(&self, query: &str) -> Result<Vec<String>, AppError>;
    async fn get_meta(&self, id: &str) -> Result<EmailMeta, AppError>;
    async fn trash(&self, id: &str) -> Result<(), AppError>;
    async fn untrash(&self, id: &str) -> Result<(), AppError>;
    async fn trash_batch(&self, _ids: &[String]) -> Result<(), AppError> {
        Err(AppError::internal("todo"))
    }
    async fn untrash_batch(&self, _ids: &[String]) -> Result<(), AppError> {
        Err(AppError::internal("todo"))
    }
}

#[derive(Deserialize)]
struct ListMessagesResponse {
    messages: Option<Vec<MessageRef>>,
    #[serde(rename = "nextPageToken")]
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct MessageRef {
    id: String,
}

#[derive(Deserialize)]
struct MessageMetaResponse {
    payload: Option<MessagePayload>,
}

#[derive(Deserialize)]
struct MessagePayload {
    headers: Option<Vec<MessageHeader>>,
}

#[derive(Deserialize)]
struct MessageHeader {
    name: String,
    value: String,
}

pub struct HttpGmailClient {
    tokens: Arc<TokenManager>,
    http: reqwest::Client,
    base_url: String,
    base_backoff: Duration,
}

impl HttpGmailClient {
    pub fn new(tokens: Arc<TokenManager>, http: reqwest::Client) -> Self {
        Self::with_base_url(tokens, http, GMAIL_API_BASE, Duration::from_secs(1))
    }

    pub fn with_base_url(
        tokens: Arc<TokenManager>,
        http: reqwest::Client,
        base_url: impl Into<String>,
        base_backoff: Duration,
    ) -> Self {
        Self {
            tokens,
            http,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            base_backoff,
        }
    }

    async fn send_with_retry(
        &self,
        method: Method,
        url: Url,
        json_body: Option<&serde_json::Value>,
    ) -> Result<String, AppError> {
        let mut attempt = 0u32;
        loop {
            let bearer = self.tokens.get_access_token().await?;
            let mut req = self
                .http
                .request(method.clone(), url.clone())
                .bearer_auth(bearer.as_str());
            if let Some(body) = json_body {
                req = req.json(body);
            }
            let res = req
                .send()
                .await
                .map_err(|e| AppError::internal(format!("Gagal terhubung ke Gmail API: {e}")))?;

            let status = res.status().as_u16();
            let retry_after = res
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map(|secs| Duration::from_secs(secs.min(60)));
            let is_success = res.status().is_success();
            let text = res.text().await.unwrap_or_default();

            if !is_success
                && (status == 429 || status >= 500 || is_quota_rate_limit(status, &text))
                && attempt < MAX_RETRIES
            {
                let delay = retry_after.unwrap_or_else(|| {
                    let mult = 1u32.checked_shl(attempt).unwrap_or(64);
                    self.base_backoff.saturating_mul(mult)
                });
                tokio::time::sleep(delay).await;
                attempt += 1;
                continue;
            }

            if !is_success {
                return Err(AppError::bad_request(sanitize_gmail_error(status, &text)));
            }

            return Ok(text);
        }
    }

    async fn call_json<T: for<'de> Deserialize<'de>>(
        &self,
        method: Method,
        url: Url,
    ) -> Result<T, AppError> {
        let text = self.send_with_retry(method, url, None).await?;
        serde_json::from_str(&text)
            .map_err(|_| AppError::internal("Respons Gmail API tidak valid."))
    }

    async fn batch_modify_chunks(
        &self,
        ids: &[String],
        add_labels: &[&str],
        remove_labels: &[&str],
    ) -> Result<(), AppError> {
        if ids.is_empty() {
            return Ok(());
        }
        for id in ids {
            validate_message_id(id)?;
        }
        let url = self.endpoint(&["messages", "batchModify"])?;
        for chunk in ids.chunks(BATCH_SIZE) {
            let mut body = serde_json::Map::new();
            body.insert("ids".into(), serde_json::json!(chunk));
            if !add_labels.is_empty() {
                body.insert("addLabelIds".into(), serde_json::json!(add_labels));
            }
            if !remove_labels.is_empty() {
                body.insert("removeLabelIds".into(), serde_json::json!(remove_labels));
            }
            self.send_with_retry(Method::POST, url.clone(), Some(&serde_json::Value::Object(body)))
                .await?;
        }
        Ok(())
    }

    fn endpoint(&self, segments: &[&str]) -> Result<Url, AppError> {
        let mut url = Url::parse(&self.base_url)
            .map_err(|_| AppError::internal("Base URL Gmail API tidak valid."))?;
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|_| AppError::internal("Base URL Gmail API tidak mendukung path."))?;
            for s in segments {
                segs.push(s);
            }
        }
        Ok(url)
    }
}

#[async_trait]
impl GmailApi for HttpGmailClient {
    async fn list_ids(&self, query: &str) -> Result<Vec<String>, AppError> {
        let mut ids = Vec::new();
        let mut page_token: Option<String> = None;
        let mut seen_tokens: HashSet<String> = HashSet::new();
        let mut pages = 0usize;
        loop {
            pages += 1;
            if pages > MAX_LIST_PAGES {
                return Err(AppError::bad_request(
                    "Terlalu banyak halaman email (batas keamanan tercapai). Persempit filter kamu.",
                ));
            }
            let mut url = self.endpoint(&["messages"])?;
            {
                let mut pairs = url.query_pairs_mut();
                pairs.append_pair("q", query);
                pairs.append_pair("maxResults", "500");
                if let Some(ref pt) = page_token {
                    pairs.append_pair("pageToken", pt);
                }
            }
            let data: ListMessagesResponse = self.call_json(Method::GET, url).await?;
            if let Some(msgs) = data.messages {
                ids.extend(
                    msgs.into_iter()
                        .map(|m| m.id)
                        .filter(|id| is_valid_message_id(id)),
                );
            }
            match data.next_page_token.filter(|s| !s.is_empty()) {
                Some(next) => {
                    if !seen_tokens.insert(next.clone()) {
                        return Err(AppError::internal(
                            "Token halaman Gmail berulang. Dibatalkan demi keamanan.",
                        ));
                    }
                    page_token = Some(next);
                }
                None => break,
            }
        }
        Ok(ids)
    }

    async fn get_meta(&self, id: &str) -> Result<EmailMeta, AppError> {
        validate_message_id(id)?;
        let mut url = self.endpoint(&["messages", id])?;
        url.query_pairs_mut()
            .append_pair("format", "metadata")
            .append_pair("metadataHeaders", "From")
            .append_pair("metadataHeaders", "Subject")
            .append_pair("metadataHeaders", "Date");
        let data: MessageMetaResponse = self.call_json(Method::GET, url).await?;
        let headers = data
            .payload
            .and_then(|p| p.headers)
            .unwrap_or_default();
        let header = |name: &str| -> String {
            headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case(name))
                .map(|h| h.value.clone())
                .unwrap_or_default()
        };
        Ok(EmailMeta {
            id: id.to_owned(),
            from: header("From"),
            subject: header("Subject"),
            date: header("Date"),
        })
    }

    async fn trash(&self, id: &str) -> Result<(), AppError> {
        validate_message_id(id)?;
        let url = self.endpoint(&["messages", id, "trash"])?;
        let _: serde_json::Value = self.call_json(Method::POST, url).await?;
        Ok(())
    }

    async fn untrash(&self, id: &str) -> Result<(), AppError> {
        validate_message_id(id)?;
        let url = self.endpoint(&["messages", id, "untrash"])?;
        let _: serde_json::Value = self.call_json(Method::POST, url).await?;
        Ok(())
    }

    async fn trash_batch(&self, ids: &[String]) -> Result<(), AppError> {
        self.batch_modify_chunks(ids, &["TRASH"], &[]).await
    }

    async fn untrash_batch(&self, ids: &[String]) -> Result<(), AppError> {
        self.batch_modify_chunks(ids, &[], &["TRASH"]).await
    }
}

pub async fn map_limit<T, U, F, Fut>(
    items: Vec<T>,
    limit: usize,
    f: F,
) -> Result<Vec<U>, AppError>
where
    T: Send + 'static,
    U: Send + 'static,
    F: Fn(T) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<U, AppError>> + Send,
{
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let total = items.len();
    let sem = Arc::new(Semaphore::new(limit.max(1)));
    let f = Arc::new(f);
    let mut set = JoinSet::new();

    for (idx, item) in items.into_iter().enumerate() {
        let sem = sem.clone();
        let f = f.clone();
        set.spawn(async move {
            let _permit = sem
                .acquire_owned()
                .await
                .map_err(|_| AppError::internal("Worker semaphore tertutup."))?;
            let val = f(item).await?;
            Ok::<(usize, U), AppError>((idx, val))
        });
    }

    let mut slots: Vec<Option<U>> = (0..total).map(|_| None).collect();
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok(Ok((idx, val))) => slots[idx] = Some(val),
            Ok(Err(err)) => {
                set.abort_all();
                return Err(err);
            }
            Err(_) => {
                set.abort_all();
                return Err(AppError::internal("Proses paralel gagal secara tak terduga."));
            }
        }
    }

    Ok(slots.into_iter().map(|s| s.expect("slot filled")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{MemSecretStore, OAuthClient, SecretStore, StoredToken};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Clone, Debug)]
    struct RecordedReq {
        method: String,
        target: String,
        auth: Option<String>,
        body: String,
    }

    async fn spawn_fake_gmail<F>(handler: F) -> (String, Arc<Mutex<Vec<RecordedReq>>>)
    where
        F: Fn(&RecordedReq, usize) -> (u16, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let rec_bg = recorded.clone();
        let handler = Arc::new(handler);
        let counter = Arc::new(AtomicUsize::new(0));
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let rec = rec_bg.clone();
                let h = handler.clone();
                let c = counter.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 65536];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    let (head, body_part) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
                    let mut lines = head.lines();
                    let req_line = lines.next().unwrap_or("");
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("").to_owned();
                    let target = parts.next().unwrap_or("").to_owned();
                    let auth = lines.find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.eq_ignore_ascii_case("authorization") {
                            Some(v.trim().to_owned())
                        } else {
                            None
                        }
                    });
                    let req = RecordedReq {
                        method,
                        target,
                        auth,
                        body: body_part.to_owned(),
                    };
                    let call_no = c.fetch_add(1, Ordering::SeqCst) + 1;
                    let (status, body) = h(&req, call_no);
                    rec.lock().unwrap().push(req);
                    let resp = if status == 204 {
                        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_owned()
                    } else {
                        format!(
                            "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    };
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://{addr}/gmail/v1/users/me"), recorded)
    }

    fn make_client(base_url: String) -> HttpGmailClient {
        let store = Arc::new(MemSecretStore::default());
        store
            .save_client(&OAuthClient {
                client_id: "cid".into(),
                client_secret: "sec".into(),
            })
            .unwrap();
        store
            .save_token(&StoredToken {
                access_token: "TOKEN".into(),
                refresh_token: Some("RT".into()),
                expires_at: i64::MAX / 2,
            })
            .unwrap();
        let http = reqwest::Client::new();
        let tokens = Arc::new(TokenManager::new(
            store,
            http.clone(),
            "http://127.0.0.1:1/unused",
        ));
        HttpGmailClient::with_base_url(tokens, http, base_url, Duration::from_millis(5))
    }

    #[tokio::test]
    async fn list_ids_follows_pagination_with_bearer_header() {
        let (base, calls) = spawn_fake_gmail(|req, _| {
            if req.target.contains("pageToken=p2") {
                (200, r#"{"messages":[{"id":"c"}]}"#.into())
            } else {
                (
                    200,
                    r#"{"messages":[{"id":"a"},{"id":"b"}],"nextPageToken":"p2"}"#.into(),
                )
            }
        })
        .await;
        let client = make_client(base);
        let ids = client.list_ids("older_than:3y").await.unwrap();
        assert_eq!(ids, vec!["a", "b", "c"]);
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert!(recorded[0].target.contains("q=older_than%3A3y"));
        assert!(recorded[0].target.contains("maxResults=500"));
        assert_eq!(recorded[0].auth.as_deref(), Some("Bearer TOKEN"));
    }

    #[tokio::test]
    async fn get_meta_extracts_headers_and_defaults_missing_date() {
        let (base, _) = spawn_fake_gmail(|_, _| {
            (
                200,
                r#"{"payload":{"headers":[{"name":"from","value":"Toko <a@x.com>"},{"name":"Subject","value":"Promo"}]}}"#
                    .into(),
            )
        })
        .await;
        let client = make_client(base);
        let m = client.get_meta("id1").await.unwrap();
        assert_eq!(
            m,
            EmailMeta {
                id: "id1".into(),
                from: "Toko <a@x.com>".into(),
                subject: "Promo".into(),
                date: String::new(),
            }
        );
    }

    #[tokio::test]
    async fn trash_and_untrash_hit_expected_post_endpoints() {
        let (base, calls) = spawn_fake_gmail(|_, _| (200, "{}".into())).await;
        let client = make_client(base);
        client.trash("id1").await.unwrap();
        client.untrash("id1").await.unwrap();
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded[0].method, "POST");
        assert_eq!(recorded[0].target, "/gmail/v1/users/me/messages/id1/trash");
        assert_eq!(recorded[1].method, "POST");
        assert_eq!(recorded[1].target, "/gmail/v1/users/me/messages/id1/untrash");
    }

    #[tokio::test]
    async fn four_xx_fails_immediately_without_retry() {
        let (base, calls) = spawn_fake_gmail(|_, _| (403, r#"{"error":"nope"}"#.into())).await;
        let client = make_client(base);
        let err = client.trash("x").await.unwrap_err();
        assert!(err.error.contains("403"));
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn retries_429_and_500_with_backoff_until_success() {
        let (base, calls) = spawn_fake_gmail(|_, n| match n {
            1 => (429, r#"{"error":"rate"}"#.into()),
            2 => (503, r#"{"error":"busy"}"#.into()),
            _ => (200, "{}".into()),
        })
        .await;
        let client = make_client(base);
        client.trash("id1").await.unwrap();
        assert_eq!(calls.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn map_limit_bounds_concurrency_and_preserves_order() {
        let running = Arc::new(AtomicUsize::new(0));
        let max_seen = Arc::new(AtomicUsize::new(0));
        let r = running.clone();
        let m = max_seen.clone();
        let out = map_limit(vec![1usize, 2, 3, 4, 5, 6], 2, move |x| {
            let r = r.clone();
            let m = m.clone();
            async move {
                let now = r.fetch_add(1, Ordering::SeqCst) + 1;
                m.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(10)).await;
                r.fetch_sub(1, Ordering::SeqCst);
                Ok(x * 10)
            }
        })
        .await
        .unwrap();
        assert_eq!(out, vec![10, 20, 30, 40, 50, 60]);
        assert_eq!(max_seen.load(Ordering::SeqCst), 2);

        let empty: Vec<usize> = map_limit(Vec::<usize>::new(), 5, |x| async move { Ok(x) })
            .await
            .unwrap();
        assert!(empty.is_empty());
    }

    #[tokio::test]
    async fn retries_403_quota_exceeded_but_fails_permission_403() {
        let (base, calls) = spawn_fake_gmail(|_, n| match n {
            1 => (
                403,
                r#"{"error":{"code":403,"message":"Quota exceeded for quota metric 'Total Query Cost' and limit 'Units per minute per user'","errors":[{"reason":"rateLimitExceeded"}]}}"#
                    .into(),
            ),
            _ => (200, "{}".into()),
        })
        .await;
        let client = make_client(base);
        client.trash("id1").await.unwrap();
        assert_eq!(calls.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn batch_trash_and_untrash_use_batch_modify_and_handle_204() {
        let (base, calls) = spawn_fake_gmail(|_, _| (204, String::new())).await;
        let client = make_client(base);
        let ids = vec!["m1".to_owned(), "m2".to_owned()];

        client.trash_batch(&ids).await.unwrap();
        client.untrash_batch(&ids).await.unwrap();

        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].method, "POST");
        assert_eq!(recorded[0].target, "/gmail/v1/users/me/messages/batchModify");
        let b0: serde_json::Value = serde_json::from_str(&recorded[0].body).unwrap();
        assert_eq!(b0["ids"], serde_json::json!(["m1", "m2"]));
        assert_eq!(b0["addLabelIds"], serde_json::json!(["TRASH"]));

        assert_eq!(recorded[1].method, "POST");
        assert_eq!(recorded[1].target, "/gmail/v1/users/me/messages/batchModify");
        let b1: serde_json::Value = serde_json::from_str(&recorded[1].body).unwrap();
        assert_eq!(b1["ids"], serde_json::json!(["m1", "m2"]));
        assert_eq!(b1["removeLabelIds"], serde_json::json!(["TRASH"]));
    }

    #[tokio::test]
    async fn rejects_invalid_message_ids_and_redacts_project_number_in_errors() {
        let (base, calls) = spawn_fake_gmail(|_, _| {
            (
                403,
                r#"{"error":{"code":403,"message":"Access denied for consumer 'project_number:1234567890'."}}"#
                    .into(),
            )
        })
        .await;
        let client = make_client(base);
        assert!(client.trash("../settings").await.is_err());
        assert!(client.trash_batch(&["ok1".into(), "bad/id".into()]).await.is_err());
        assert_eq!(calls.lock().unwrap().len(), 0);

        let err = client.trash("abc123").await.unwrap_err();
        assert!(err.error.contains("project_number:[REDACTED]"));
        assert!(!err.error.contains("1234567890"));
    }

    #[tokio::test]
    async fn list_ids_aborts_on_looping_next_page_token() {
        let (base, _) = spawn_fake_gmail(|_, _| {
            (
                200,
                r#"{"messages":[{"id":"a1"}],"nextPageToken":"stuck-token"}"#.into(),
            )
        })
        .await;
        let client = make_client(base);
        let err = client.list_ids("older_than:1y").await.unwrap_err();
        assert!(err.error.contains("berulang"));
    }
}
