use crate::error::AppError;
use crate::store::{OAuthClient, SecretStore, StoredToken};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex};
use url::Url;
use zeroize::Zeroizing;

// gmail.modify: baca + buang ke Trash. Sengaja BUKAN https://mail.google.com/
// (scope itu yang bisa hapus permanen).
pub const SCOPE: &str = "https://www.googleapis.com/auth/gmail.modify";
pub const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const MAX_CALLBACK_REQUESTS: usize = 50;

#[derive(Deserialize)]
struct TokenApiResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    error: Option<String>,
    error_description: Option<String>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn generate_state() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn generate_pkce_pair() -> (Zeroizing<String>, String) {
    let mut raw = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(&mut *raw);
    let verifier = Zeroizing::new(URL_SAFE_NO_PAD.encode(*raw));
    let digest = Sha256::digest(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(digest);
    (verifier, challenge)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn parse_credentials_json(raw: &str) -> Result<OAuthClient, AppError> {
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| {
        AppError::bad_request(
            "File credentials.json rusak atau bukan JSON yang valid. Ikuti langkah Setup di README.",
        )
    })?;
    let section = value
        .get("installed")
        .or_else(|| value.get("web"))
        .ok_or_else(|| {
            AppError::bad_request(
                "File bukan OAuth client Google (tipe \"Desktop app\").",
            )
        })?;
    let client_id = section
        .get("client_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::bad_request("File credentials.json tidak punya client_id yang valid.")
        })?;
    let client_secret = section
        .get("client_secret")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::bad_request("File credentials.json tidak punya client_secret yang valid.")
        })?;
    Ok(OAuthClient {
        client_id: client_id.to_owned(),
        client_secret: client_secret.to_owned(),
    })
}

async fn token_request(
    http: &reqwest::Client,
    token_url: &str,
    params: &[(&str, &str)],
) -> Result<StoredToken, AppError> {
    let res = http
        .post(token_url)
        .form(params)
        .send()
        .await
        .map_err(|e| AppError::internal(format!("Gagal terhubung ke Google OAuth: {e}")))?;
    let ok = res.status().is_success();
    let data: TokenApiResponse = res
        .json()
        .await
        .map_err(|_| AppError::internal("Respons Google OAuth tidak valid."))?;
    if !ok {
        let reason = data
            .error_description
            .or(data.error)
            .unwrap_or_else(|| "gagal ambil token".into());
        return Err(AppError::bad_request(format!("Gagal ambil token: {reason}")));
    }
    let access_token = data
        .access_token
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::internal("Google OAuth tidak mengembalikan access_token."))?;
    let expires_in = data.expires_in.unwrap_or(3600).max(60);
    let expires_at = now_ms() + (expires_in - 60) * 1000;
    Ok(StoredToken {
        access_token,
        refresh_token: data.refresh_token.filter(|s| !s.is_empty()),
        expires_at,
    })
}

async fn write_http_response(
    sock: &mut tokio::net::TcpStream,
    status: &str,
    body: Option<&str>,
) {
    let resp = match body {
        Some(html) => format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{html}",
            html.len()
        ),
        None => format!(
            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n"
        ),
    };
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.shutdown().await;
}

pub async fn run_oauth_login<F>(
    http: &reqwest::Client,
    client: &OAuthClient,
    token_url: &str,
    open_url: F,
    cancel_rx: oneshot::Receiver<()>,
    timeout: Duration,
) -> Result<StoredToken, AppError>
where
    F: FnOnce(String) -> Result<(), AppError>,
{
    run_oauth_login_with_limit(
        http,
        client,
        token_url,
        open_url,
        cancel_rx,
        timeout,
        MAX_CALLBACK_REQUESTS,
    )
    .await
}

pub async fn run_oauth_login_with_limit<F>(
    http: &reqwest::Client,
    client: &OAuthClient,
    token_url: &str,
    open_url: F,
    mut cancel_rx: oneshot::Receiver<()>,
    timeout: Duration,
    max_requests: usize,
) -> Result<StoredToken, AppError>
where
    F: FnOnce(String) -> Result<(), AppError>,
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| AppError::internal(format!("Gagal membuka callback lokal OAuth: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| AppError::internal(format!("Gagal membaca port callback OAuth: {e}")))?
        .port();
    let expected_host = format!("127.0.0.1:{port}");
    let redirect_uri = format!("http://{expected_host}");
    let state = generate_state();
    let (code_verifier, code_challenge) = generate_pkce_pair();

    let mut auth_url = Url::parse(AUTH_URL).expect("static AUTH_URL is valid");
    auth_url
        .query_pairs_mut()
        .append_pair("client_id", &client.client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPE)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("state", &state)
        .append_pair("code_challenge", &code_challenge)
        .append_pair("code_challenge_method", "S256");

    open_url(auth_url.to_string())?;

    let deadline = tokio::time::Instant::now() + timeout;
    let mut seen_requests = 0usize;
    let code = loop {
        let accepted = tokio::select! {
            res = listener.accept() => res,
            _ = &mut cancel_rx => {
                return Err(AppError::bad_request("Login dibatalkan."));
            }
            _ = tokio::time::sleep_until(deadline) => {
                return Err(AppError::bad_request("Waktu login habis. Coba klik Login Google lagi."));
            }
        };

        let (mut sock, _) = match accepted {
            Ok(pair) => pair,
            Err(_) => continue,
        };
        seen_requests += 1;
        if seen_requests > max_requests {
            let mut drain = [0u8; 1024];
            let _ = tokio::time::timeout(Duration::from_millis(200), sock.read(&mut drain)).await;
            write_http_response(&mut sock, "429 Too Many Requests", None).await;
            return Err(AppError::bad_request(
                "Terlalu banyak permintaan pada callback login. Coba login lagi.",
            ));
        }

        let mut buf = vec![0u8; 8192];
        let n = match tokio::time::timeout(Duration::from_secs(5), sock.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => n,
            _ => continue,
        };
        let req_text = String::from_utf8_lossy(&buf[..n]);
        let mut lines = req_text.lines();
        let Some(request_line) = lines.next() else {
            write_http_response(&mut sock, "400 Bad Request", None).await;
            continue;
        };
        // Tolak Host selain 127.0.0.1:<port> untuk mencegah DNS rebinding pada callback sementara.
        let host_ok = lines
            .take_while(|l| !l.is_empty())
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case("host").then(|| v.trim())
            })
            .is_some_and(|h| h.eq_ignore_ascii_case(&expected_host));
        if !host_ok {
            write_http_response(&mut sock, "403 Forbidden", None).await;
            continue;
        }
        let mut line_parts = request_line.split_whitespace();
        let method = line_parts.next().unwrap_or("");
        let target = line_parts.next().unwrap_or("/");
        if method != "GET" {
            write_http_response(&mut sock, "405 Method Not Allowed", None).await;
            continue;
        }
        if !target.starts_with('/') {
            write_http_response(&mut sock, "400 Bad Request", None).await;
            continue;
        }
        let Ok(parsed) = Url::parse(&format!("{redirect_uri}{target}")) else {
            write_http_response(&mut sock, "400 Bad Request", None).await;
            continue;
        };
        let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
        let code = params.get("code").cloned();
        let error = params.get("error").cloned();

        // Abaikan request non-callback seperti /favicon.ico.
        if code.is_none() && error.is_none() {
            write_http_response(&mut sock, "204 No Content", None).await;
            continue;
        }

        if let Some(err) = error {
            let safe_err = escape_html(&err);
            write_http_response(
                &mut sock,
                "200 OK",
                Some(&format!("<h2>Login gagal: {safe_err}</h2>")),
            )
            .await;
            return Err(AppError::bad_request(format!("Login dibatalkan: {err}")));
        }

        let got_state = params.get("state").map(String::as_str).unwrap_or("");
        if !constant_time_eq(got_state.as_bytes(), state.as_bytes()) {
            write_http_response(
                &mut sock,
                "400 Bad Request",
                Some("<h2>Permintaan login tidak valid (state mismatch).</h2>"),
            )
            .await;
            return Err(AppError::bad_request(
                "Permintaan login tidak valid (state tidak cocok). Coba login lagi.",
            ));
        }

        write_http_response(
            &mut sock,
            "200 OK",
            Some("<h2>Login berhasil ✅ Tab ini boleh ditutup.</h2>"),
        )
        .await;
        break code.unwrap();
    };
    drop(listener);

    token_request(
        http,
        token_url,
        &[
            ("code", code.as_str()),
            ("client_id", client.client_id.as_str()),
            ("client_secret", client.client_secret.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", code_verifier.as_str()),
        ],
    )
    .await
}

pub struct TokenManager {
    store: Arc<dyn SecretStore>,
    http: reqwest::Client,
    token_url: String,
    refresh_lock: Mutex<()>,
}

impl TokenManager {
    pub fn new(
        store: Arc<dyn SecretStore>,
        http: reqwest::Client,
        token_url: impl Into<String>,
    ) -> Self {
        Self {
            store,
            http,
            token_url: token_url.into(),
            refresh_lock: Mutex::new(()),
        }
    }

    pub async fn get_access_token(&self) -> Result<Zeroizing<String>, AppError> {
        let token = self
            .store
            .load_token()?
            .ok_or_else(|| AppError::bad_request("Belum login. Klik Login Google dulu."))?;
        if now_ms() < token.expires_at {
            return Ok(Zeroizing::new(token.access_token.clone()));
        }

        let _guard = self.refresh_lock.lock().await;
        // Re-cek setelah dapat lock: mungkin task lain baru selesai refresh.
        let latest = self
            .store
            .load_token()?
            .ok_or_else(|| AppError::bad_request("Belum login. Klik Login Google dulu."))?;
        if now_ms() < latest.expires_at {
            return Ok(Zeroizing::new(latest.access_token.clone()));
        }

        let refresh_token = Zeroizing::new(latest.refresh_token.clone().ok_or_else(|| {
            AppError::bad_request("Sesi habis. Klik Login ulang untuk masuk lagi.")
        })?);
        let client = self.store.load_client()?.ok_or_else(|| {
            AppError::bad_request("Belum ada credentials.json. Pilih credentials.json dulu.")
        })?;

        let fresh = token_request(
            &self.http,
            &self.token_url,
            &[
                ("refresh_token", refresh_token.as_str()),
                ("client_id", client.client_id.as_str()),
                ("client_secret", client.client_secret.as_str()),
                ("grant_type", "refresh_token"),
            ],
        )
        .await
        .map_err(|_| AppError::bad_request("Sesi habis. Klik Login ulang untuk masuk lagi."))?;

        let merged = StoredToken {
            access_token: fresh.access_token.clone(),
            refresh_token: fresh
                .refresh_token
                .clone()
                .or_else(|| latest.refresh_token.clone()),
            expires_at: fresh.expires_at,
        };
        self.store.save_token(&merged)?;
        Ok(Zeroizing::new(merged.access_token.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MemSecretStore;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use url::Url;

    async fn spawn_mock_token_server(
        response_body: String,
        delay: Duration,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_bg = calls.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                calls_bg.fetch_add(1, Ordering::SeqCst);
                let body = response_body.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://{addr}/token"), calls)
    }

    #[test]
    fn parse_credentials_accepts_installed_and_web_and_rejects_invalid() {
        let installed = r#"{"installed":{"client_id":"cid-1","client_secret":"sec-1"}}"#;
        assert_eq!(
            parse_credentials_json(installed).unwrap(),
            OAuthClient {
                client_id: "cid-1".into(),
                client_secret: "sec-1".into(),
            }
        );

        let web = r#"{"web":{"client_id":"cid-2","client_secret":"sec-2"}}"#;
        assert_eq!(
            parse_credentials_json(web).unwrap(),
            OAuthClient {
                client_id: "cid-2".into(),
                client_secret: "sec-2".into(),
            }
        );

        assert!(parse_credentials_json(r#"{"installed":{"client_id":"cid-1"}}"#).is_err());
        assert!(
            parse_credentials_json(r#"{"installed":{"client_id":"   ","client_secret":"s"}}"#)
                .is_err()
        );
        assert!(parse_credentials_json("not json").is_err());
    }

    #[tokio::test]
    async fn oauth_loopback_ignores_favicon_and_accepts_valid_callback() {
        let (token_url, calls) = spawn_mock_token_server(
            r#"{"access_token":"at-1","refresh_token":"rt-1","expires_in":3600}"#.into(),
            Duration::ZERO,
        )
        .await;
        let http = reqwest::Client::new();
        let client = OAuthClient {
            client_id: "cid".into(),
            client_secret: "sec".into(),
        };
        let (url_tx, url_rx) = oneshot::channel::<String>();
        let (_cancel_tx, cancel_rx) = oneshot::channel::<()>();

        let login_task = tokio::spawn({
            let http = http.clone();
            let client = client.clone();
            async move {
                run_oauth_login(
                    &http,
                    &client,
                    &token_url,
                    |u| {
                        let _ = url_tx.send(u);
                        Ok(())
                    },
                    cancel_rx,
                    Duration::from_secs(5),
                )
                .await
            }
        });

        let auth_url = Url::parse(&url_rx.await.unwrap()).unwrap();
        let params: std::collections::HashMap<_, _> = auth_url.query_pairs().into_owned().collect();
        assert_eq!(params.get("scope").map(String::as_str), Some(SCOPE));
        assert_eq!(params.get("code_challenge_method").map(String::as_str), Some("S256"));
        assert!(params.get("code_challenge").is_some_and(|c| c.len() >= 43));
        let redirect_uri = params.get("redirect_uri").unwrap();
        let state = params.get("state").unwrap();
        assert!(state.len() >= 32);

        // Host header spoofed (DNS rebinding) must be rejected with 403 without aborting login
        let spoof = http
            .get(format!("{redirect_uri}/?code=evil&state={state}"))
            .header("Host", "evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(spoof.status().as_u16(), 403);

        // Browser fetches /favicon.ico first — must be ignored without aborting login
        let fav = http.get(format!("{redirect_uri}/favicon.ico")).send().await.unwrap();
        assert!(fav.status().is_success() || fav.status().as_u16() == 404);

        let cb = http
            .get(format!("{redirect_uri}/?code=auth-code-123&state={state}"))
            .send()
            .await
            .unwrap();
        assert_eq!(cb.status().as_u16(), 200);
        assert_eq!(
            cb.headers()
                .get("content-security-policy")
                .and_then(|v| v.to_str().ok()),
            Some("default-src 'none'")
        );

        let token = login_task.await.unwrap().unwrap();
        assert_eq!(token.access_token, "at-1");
        assert_eq!(token.refresh_token.as_deref(), Some("rt-1"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn oauth_loopback_rejects_csrf_state_mismatch() {
        let (token_url, _) = spawn_mock_token_server("{}".into(), Duration::ZERO).await;
        let http = reqwest::Client::new();
        let client = OAuthClient {
            client_id: "cid".into(),
            client_secret: "sec".into(),
        };
        let (url_tx, url_rx) = oneshot::channel::<String>();
        let (_cancel_tx, cancel_rx) = oneshot::channel::<()>();

        let login_task = tokio::spawn({
            let http = http.clone();
            async move {
                run_oauth_login(
                    &http,
                    &client,
                    &token_url,
                    |u| {
                        let _ = url_tx.send(u);
                        Ok(())
                    },
                    cancel_rx,
                    Duration::from_secs(5),
                )
                .await
            }
        });

        let auth_url = Url::parse(&url_rx.await.unwrap()).unwrap();
        let redirect_uri = auth_url
            .query_pairs()
            .find(|(k, _)| k == "redirect_uri")
            .unwrap()
            .1
            .into_owned();

        let cb = http
            .get(format!("{redirect_uri}/?code=evil&state=wrong-state"))
            .send()
            .await
            .unwrap();
        assert_eq!(cb.status().as_u16(), 400);
        assert!(login_task.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn oauth_loopback_cancels_immediately_on_cancel_signal() {
        let (token_url, _) = spawn_mock_token_server("{}".into(), Duration::ZERO).await;
        let http = reqwest::Client::new();
        let client = OAuthClient {
            client_id: "cid".into(),
            client_secret: "sec".into(),
        };
        let (url_tx, url_rx) = oneshot::channel::<String>();
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();

        let login_task = tokio::spawn(async move {
            run_oauth_login(
                &http,
                &client,
                &token_url,
                |u| {
                    let _ = url_tx.send(u);
                    Ok(())
                },
                cancel_rx,
                Duration::from_secs(30),
            )
            .await
        });

        let _ = url_rx.await.unwrap();
        let _ = cancel_tx.send(());
        let res = tokio::time::timeout(Duration::from_secs(2), login_task)
            .await
            .expect("login should cancel promptly")
            .unwrap();
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn token_manager_preserves_refresh_token_when_omitted_by_google() {
        let (token_url, _) = spawn_mock_token_server(
            r#"{"access_token":"new-at","expires_in":3600}"#.into(),
            Duration::ZERO,
        )
        .await;
        let store = Arc::new(MemSecretStore::default());
        store
            .save_client(&OAuthClient {
                client_id: "cid".into(),
                client_secret: "sec".into(),
            })
            .unwrap();
        store
            .save_token(&StoredToken {
                access_token: "old-at".into(),
                refresh_token: Some("orig-rt".into()),
                expires_at: 0,
            })
            .unwrap();

        let mgr = TokenManager::new(store.clone(), reqwest::Client::new(), token_url);
        let at = mgr.get_access_token().await.unwrap();
        assert_eq!(at.as_str(), "new-at");
        let saved = store.load_token().unwrap().unwrap();
        assert_eq!(saved.access_token, "new-at");
        assert_eq!(saved.refresh_token.as_deref(), Some("orig-rt"));
    }

    #[tokio::test]
    async fn token_manager_serializes_concurrent_refreshes() {
        let (token_url, calls) = spawn_mock_token_server(
            r#"{"access_token":"fresh-at","expires_in":3600}"#.into(),
            Duration::from_millis(60),
        )
        .await;
        let store = Arc::new(MemSecretStore::default());
        store
            .save_client(&OAuthClient {
                client_id: "cid".into(),
                client_secret: "sec".into(),
            })
            .unwrap();
        store
            .save_token(&StoredToken {
                access_token: "expired-at".into(),
                refresh_token: Some("rt".into()),
                expires_at: 0,
            })
            .unwrap();

        let mgr = Arc::new(TokenManager::new(store, reqwest::Client::new(), token_url));
        let mut handles = Vec::new();
        for _ in 0..5 {
            let m = mgr.clone();
            handles.push(tokio::spawn(async move { m.get_access_token().await.unwrap() }));
        }
        for h in handles {
            assert_eq!(h.await.unwrap().as_str(), "fresh-at");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn oauth_loopback_aborts_when_flooded_past_request_limit() {
        let (token_url, _) = spawn_mock_token_server("{}".into(), Duration::ZERO).await;
        let http = reqwest::Client::new();
        let client = OAuthClient {
            client_id: "cid".into(),
            client_secret: "sec".into(),
        };
        let (url_tx, url_rx) = oneshot::channel::<String>();
        let (_cancel_tx, cancel_rx) = oneshot::channel::<()>();

        let login_task = tokio::spawn({
            let http = http.clone();
            async move {
                run_oauth_login_with_limit(
                    &http,
                    &client,
                    &token_url,
                    |u| {
                        let _ = url_tx.send(u);
                        Ok(())
                    },
                    cancel_rx,
                    Duration::from_secs(5),
                    2,
                )
                .await
            }
        });

        let auth_url = Url::parse(&url_rx.await.unwrap()).unwrap();
        let redirect_uri = auth_url
            .query_pairs()
            .find(|(k, _)| k == "redirect_uri")
            .unwrap()
            .1
            .into_owned();

        assert_eq!(http.get(format!("{redirect_uri}/favicon.ico")).send().await.unwrap().status().as_u16(), 204);
        assert_eq!(http.get(format!("{redirect_uri}/favicon.ico")).send().await.unwrap().status().as_u16(), 204);
        assert_eq!(http.get(format!("{redirect_uri}/favicon.ico")).send().await.unwrap().status().as_u16(), 429);
        assert!(login_task.await.unwrap().is_err());
    }
}
