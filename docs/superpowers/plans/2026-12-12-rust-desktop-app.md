# gmail-cleaner Rust Desktop App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a standalone, hardened Tauri v2 + pure Rust desktop application inside `e:\Projects\gmail-cleaner` that matches `assets/ui-desktop.png` pixel-for-pixel, stores OAuth credentials/tokens in Windows Credential Manager, and keeps the existing Node.js CLI and all 18 Node tests intact.

**Architecture:** `src-tauri/` hosts a Tauri v2 desktop shell embedding `../ui/index.html` directly (zero npm build pipeline, no persistent local HTTP server). All business logic (`query`, `store`, `auth`, `gmail`, `logs`, `jobs`, `commands`) is written in pure async Rust behind testable traits (`SecretStore`, `GmailApi`) and exposed over Tauri IPC with strict Capabilities ACL, strict CSP (`connect-src 'self'`), and hardened release settings (`LTO`, `strip`, `panic = "abort"`, DevTools disabled in release). `ui/index.html` gains a thin dual-mode transport adapter so it works identically in both Tauri desktop mode and `node cli.js ui`.

**Tech Stack:** Rust 1.100.1 (MSVC), Tauri v2 (`tauri = "2"`, `tauri-plugin-dialog = "2"`, `tauri-plugin-opener = "2"`, `tauri-plugin-single-instance = "2"`), `tokio`, `reqwest` (`rustls-tls`), `keyring` (Windows Credential Manager), `serde` / `serde_json`, `url`, `rand`, `chrono`, `thiserror`, plain HTML/CSS/JS (`ui/index.html`).

**Spec:** `docs/superpowers/specs/2026-12-12-rust-desktop-app-design.md`

## Global Constraints

- **Toolchain invocation on this Windows host:** Always prepend `C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin` to `PATH` before invoking `cargo`/`rustc` (avoids `rustup` shim hangs in non-interactive PowerShell). Run Node tests via `node --test` (not `npm test`, since PowerShell blocks `npm.ps1`).
- **Zero npm dependencies added to root `package.json`:** `tauri.conf.json` uses `frontendDist: "../ui"` and `withGlobalTauri: true` with no bundler.
- **Exact UI parity with `assets/ui-desktop.png`:** Initial window is `1440 × 860` (clamped at startup to active monitor work area), `minWidth: 900`, `minHeight: 620`. Connected top-right header remains visually identical to `assets/ui-desktop.png` (`Tersambung ke Gmail` + `Login ulang`).
- **Security & Gmail safety invariants:** Scope hardcoded to `https://www.googleapis.com/auth/gmail.modify` (never permanent delete); `-is:starred -is:important` always appended; at least one filter required; count re-verified in Rust before trashing; restore log written before trashing; no persistent local HTTP server for app UI; no secrets returned over IPC or logged; release profile uses `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"` and omits `devtools`.
- **Windows Credential Manager blob limit:** Store only compact `OAuthClient` and `StoredToken` JSON under service `"com.bagussedana.gmail-cleaner"` (`"oauth_client"`, `"oauth_token"`), always `< 2560` bytes.
- **Single-repo compatibility:** Existing Node CLI (`cli.js`, `lib/`, `test/`) stays functional and all 18 tests in `node --test` must pass. Never commit `credentials.json`, `token.json`, `logs/`, or `src-tauri/target/`.
- **Language:** User-facing error/status copy matches the friendly Indonesian style of `lib/*.js` and `ui/index.html`.

## Review Focus

1. **Google omitting `refresh_token` on token refresh:** Refresh response often contains only a fresh `access_token` and `expires_in`; must preserve the stored `refresh_token` rather than overwriting it with empty/None. *(Pinned in Task 2)*
2. **Browser requesting `/favicon.ico` on the ephemeral OAuth callback server:** Must respond 204/404 and keep waiting for the real `/?code=...&state=...` request instead of failing login prematurely. *(Pinned in Task 2)*
3. **Oversized or malformed `credentials.json`:** Must reject missing/empty `client_id` or `client_secret`, and serialized Credential Manager payloads must stay strictly under Windows's 2,560-byte blob limit. *(Pinned in Task 2)*
4. **Concurrent Gmail API requests hitting an expired token simultaneously (`CONCURRENCY = 5`):** Must serialize refresh behind an async mutex so only one `grant_type=refresh_token` request is sent. *(Pinned in Task 2)*
5. **Path traversal / corrupt JSON in `logs/` and untrusted URLs passed to `open_external_url`:** Must reject non-matching filenames (`../token.json`, subdirectories) on restore, skip corrupt JSON files when listing logs, and allow only `https://github.com/BagusSedana/gmail-cleaner...` and `https://console.cloud.google.com...` in `open_external_url`. *(Pinned in Tasks 4 & 5)*

---

## File Structure Map

| File | Responsibility |
|---|---|
| `.gitignore` | Add `src-tauri/target` |
| `src-tauri/Cargo.toml` | Crate dependencies, `lib` + `bin` targets, hardened `[profile.release]` |
| `src-tauri/build.rs` | `tauri_build::build()` |
| `src-tauri/tauri.conf.json` | App metadata, `1440×860` window, `frontendDist: "../ui"`, `withGlobalTauri: true`, strict CSP, Windows bundle metadata |
| `src-tauri/capabilities/default.json` | Minimal Tauri v2 ACL (`core:default`, `dialog:allow-open`, `opener:default`) |
| `src-tauri/icons/*` | App icons (`icon.ico`, `icon.png`, `32x32.png`, `128x128.png`, `128x128@2x.png`) matching dark circular envelope motif |
| `src-tauri/src/error.rs` | `AppError` enum serializing cleanly to `{ error, count? }` |
| `src-tauri/src/query.rs` | `Filters`, `PROTECT`, `build_query(&Filters) -> Result<String, AppError>` |
| `src-tauri/src/store.rs` | `OAuthClient`, `StoredToken`, `SecretStore` trait, `KeyringSecretStore`, `MemSecretStore` |
| `src-tauri/src/auth.rs` | `SCOPE`, `parse_credentials_json`, `run_oauth_login`, `TokenManager` |
| `src-tauri/src/gmail.rs` | `EmailMeta`, `GmailApi` trait, `HttpGmailClient` (retry/backoff), `map_limit` |
| `src-tauri/src/logs.rs` | `TrashLogFile`, `LogSummary`, `is_valid_log_name`, `write_trash_log`, `read_trash_log`, `list_logs` |
| `src-tauri/src/jobs.rs` | `JobType`, `JobStatus`, `JobSnapshot`, `LoginState`, `CleanerService` (preview, trash, restore, clear_credentials, status) |
| `src-tauri/src/commands.rs` | `AppState`, `validate_external_url`, all 10 Tauri IPC commands |
| `src-tauri/src/lib.rs` | Module wiring, Tauri builder, plugins, monitor work-area clamping, close-while-running guard |
| `src-tauri/src/main.rs` | Windows GUI subsystem entry calling `gmail_cleaner_lib::run()` |
| `ui/index.html` | Dual-mode Tauri IPC / Node HTTP adapter, Tauri-only credentials import/replace/cancel/logout wiring, external link opener |
| `README.md` | Document desktop app usage & Rust build instructions alongside existing Node CLI |

---

### Task 1: Tauri v2 Scaffolding, Icons, Security Config, `error.rs` & `query.rs`

**Files:**
- Modify: `.gitignore`
- Create: `src-tauri/Cargo.toml`
- Create: `src-tauri/build.rs`
- Create: `src-tauri/tauri.conf.json`
- Create: `src-tauri/capabilities/default.json`
- Create: `src-tauri/icons/32x32.png`, `src-tauri/icons/128x128.png`, `src-tauri/icons/128x128@2x.png`, `src-tauri/icons/icon.png`, `src-tauri/icons/icon.ico`
- Create: `src-tauri/src/main.rs`
- Create: `src-tauri/src/lib.rs`
- Create: `src-tauri/src/error.rs`
- Create: `src-tauri/src/query.rs`

**Interfaces:**
- Produces in `error.rs`:
  - `pub struct AppError { pub error: String, pub count: Option<usize> }` (`Serialize`, `Debug`, `Display`, `Error`)
  - Helper constructors: `AppError::bad_request(msg)`, `AppError::conflict(msg)`, `AppError::count_mismatch(msg, count)`, `AppError::not_found(msg)`, `AppError::internal(msg)`
- Produces in `query.rs`:
  - `pub const PROTECT: &str = "-is:starred -is:important";`
  - `pub struct Filters { #[serde(rename = "older-than")] pub older_than: Option<String>, pub before: Option<String>, pub category: Option<String>, pub from: Option<String>, pub query: Option<String> }` (`Debug`, `Default`, `Clone`, `Serialize`, `Deserialize`)
  - `pub fn build_query(opts: &Filters) -> Result<String, AppError>`

- [ ] **Step 1: Scaffold `src-tauri/` config, `.gitignore`, and generate app icons**

  1. Append `src-tauri/target` to `.gitignore`.
  2. Create `src-tauri/Cargo.toml` with package `name = "gmail-cleaner"`, `version = "1.0.0"`, `edition = "2021"`, `[lib] name = "gmail_cleaner_lib"`, `tauri-build = "2"`, dependencies:
     - `tauri = { version = "2", features = [] }` (no `devtools` feature)
     - `tauri-plugin-dialog = "2"`
     - `tauri-plugin-opener = "2"`
     - `tauri-plugin-single-instance = "2"`
     - `tokio = { version = "1", features = ["rt-multi-thread", "macros", "net", "io-util", "sync", "time"] }`
     - `reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls", "http2"] }`
     - `serde = { version = "1", features = ["derive"] }`
     - `serde_json = "1"`
     - `keyring = { version = "3", features = ["windows-native"] }`
     - `url = "2"`
     - `rand = "0.8"`
     - `chrono = { version = "0.4", default-features = false, features = ["clock"] }`
     - `async-trait = "0.1"`
     - `dev-dependencies`: `tempfile = "3"`
     - `[profile.release]`: `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`.
  3. Create `src-tauri/build.rs` calling `tauri_build::build()`.
  4. Create `src-tauri/tauri.conf.json`:
     - `productName`: `"gmail-cleaner"`, `version`: `"1.0.0"`, `identifier`: `"com.bagussedana.gmail-cleaner"`
     - `build`: `{ "frontendDist": "../ui" }`
     - `app`:
       - `withGlobalTauri`: `true`
       - `windows`: single main window (`label: "main"`, `title: "gmail-cleaner"`, `width: 1440`, `height: 860`, `minWidth: 900`, `minHeight: 620`, `center: true`, `resizable: true`)
       - `security.csp`: `"default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"`
     - `bundle`: `{ "active": true, "targets": ["nsis", "msi"], "icon": ["icons/32x32.png", "icons/128x128.png", "icons/128x128@2x.png", "icons/icon.ico"] }`
  5. Create `src-tauri/capabilities/default.json` granting only `"core:default"`, `"dialog:allow-open"`, `"opener:default"` on window `["main"]`.
  6. Generate clean dark circular envelope icon assets (`32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.png`, `icon.ico`) into `src-tauri/icons/` via a one-off Python script (using `zlib`/`struct` or Pillow, run from scratch dir — do not commit generator script).
  7. Create minimal `src-tauri/src/main.rs`, `src-tauri/src/lib.rs` (exporting `pub mod error; pub mod query;` + placeholder `pub fn run()`), and `src-tauri/src/error.rs`.

- [ ] **Step 2: Write failing unit tests in `src-tauri/src/query.rs`**

  Create `src-tauri/src/query.rs` with stub `build_query` returning `Err(AppError::internal("todo"))` and tests:
  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;

      #[test]
      fn combines_all_filters_and_always_protects_starred_and_important() {
          let q = build_query(&Filters {
              older_than: Some("3y".into()),
              before: Some("2022-01-01".into()),
              category: Some("promotions,social".into()),
              from: Some("a@x.com, toko.com".into()),
              query: Some("has:attachment".into()),
          }).unwrap();
          assert_eq!(
              q,
              format!("older_than:3y before:2022/01/01 (category:promotions OR category:social) (from:a@x.com OR from:toko.com) (has:attachment) {PROTECT}")
          );
      }

      #[test]
      fn single_value_has_no_parentheses_and_lowercases_category() {
          let q = build_query(&Filters {
              category: Some("Promotions".into()),
              ..Default::default()
          }).unwrap();
          assert_eq!(q, format!("category:promotions {PROTECT}"));
      }

      #[test]
      fn protection_always_appended_even_with_free_query() {
          let q = build_query(&Filters {
              query: Some("is:starred".into()),
              ..Default::default()
          }).unwrap();
          assert!(q.ends_with("-is:starred -is:important"));
      }

      #[test]
      fn rejects_empty_or_whitespace_filters() {
          assert!(build_query(&Filters::default()).unwrap_err().error.contains("minimal satu filter"));
          assert!(build_query(&Filters { from: Some(" , ".into()), ..Default::default() })
              .unwrap_err().error.contains("minimal satu filter"));
      }

      #[test]
      fn rejects_invalid_filter_formats() {
          assert!(build_query(&Filters { older_than: Some("3 tahun".into()), ..Default::default() })
              .unwrap_err().error.contains("older-than"));
          assert!(build_query(&Filters { before: Some("01-01-2022".into()), ..Default::default() })
              .unwrap_err().error.contains("before"));
          assert!(build_query(&Filters { category: Some("spam".into()), ..Default::default() })
              .unwrap_err().error.contains("Kategori"));
      }
  }
  ```

- [ ] **Step 3: Run `cargo test query` to verify tests fail**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test query
  ```
  Expected: Compiles and all 5 `query::tests::*` fail on `"todo"`.

- [ ] **Step 4: Implement `build_query` in `src-tauri/src/query.rs`**

  Implement exact validation and formatting rules matching `lib/query.js` (trim inputs, validate digits+`d|m|y` for `older-than`, `YYYY-M-D` / `YYYY/M/D` normalized to `/` for `before`, lowercase + allowlist `["promotions", "social", "updates", "forums", "primary"]` for `category`, comma-split non-empty for `from`, parenthesize `query`, reject when `parts.is_empty()`, append `PROTECT`).

- [ ] **Step 5: Run `cargo test query` to verify all tests pass**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test query
  ```
  Expected: `5 passed; 0 failed`.

- [ ] **Step 6: Commit Task 1**

  ```powershell
  Set-Location 'e:\Projects\gmail-cleaner'; git add .gitignore docs/superpowers/specs/2026-12-12-rust-desktop-app-design.md docs/superpowers/plans/2026-12-12-rust-desktop-app.md src-tauri/; git commit -m "feat(desktop): scaffold Tauri v2 app, security config, and query module"
  ```

---

### Task 2: Credential Store (`store.rs`) & OAuth Login/Refresh (`auth.rs`)

**Files:**
- Create: `src-tauri/src/store.rs`
- Create: `src-tauri/src/auth.rs`
- Modify: `src-tauri/src/lib.rs` (export `pub mod store; pub mod auth;`)

**Interfaces:**
- Consumes: `crate::error::AppError`
- Produces in `store.rs`:
  - `pub const SERVICE_NAME: &str = "com.bagussedana.gmail-cleaner";`
  - `pub struct OAuthClient { pub client_id: String, pub client_secret: String }` (`Debug` redacting secret, `Clone`, `Serialize`, `Deserialize`, `PartialEq`, `Eq`)
  - `pub struct StoredToken { pub access_token: String, pub refresh_token: Option<String>, pub expires_at: i64 }` (`Debug` redacting tokens, `Clone`, `Serialize`, `Deserialize`, `PartialEq`, `Eq`)
  - `pub trait SecretStore: Send + Sync`:
    - `fn load_client(&self) -> Result<Option<OAuthClient>, AppError>`
    - `fn save_client(&self, client: &OAuthClient) -> Result<(), AppError>`
    - `fn delete_client(&self) -> Result<(), AppError>`
    - `fn load_token(&self) -> Result<Option<StoredToken>, AppError>`
    - `fn save_token(&self, token: &StoredToken) -> Result<(), AppError>`
    - `fn delete_token(&self) -> Result<(), AppError>`
  - `pub struct KeyringSecretStore;` implementing `SecretStore` using `keyring::Entry::new(SERVICE_NAME, key)`
  - `pub struct MemSecretStore` implementing `SecretStore` (for unit/integration tests)
- Produces in `auth.rs`:
  - `pub const SCOPE: &str = "https://www.googleapis.com/auth/gmail.modify";`
  - `pub const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";`
  - `pub const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";`
  - `pub fn parse_credentials_json(raw: &str) -> Result<OAuthClient, AppError>`
  - `pub async fn run_oauth_login<F>(http: &reqwest::Client, client: &OAuthClient, token_url: &str, open_url: F, cancel_rx: tokio::sync::oneshot::Receiver<()>, timeout: std::time::Duration) -> Result<StoredToken, AppError> where F: FnOnce(String) -> Result<(), AppError>`
  - `pub struct TokenManager` with `pub fn new(store: Arc<dyn SecretStore>, http: reqwest::Client, token_url: impl Into<String>) -> Self` and `pub async fn get_access_token(&self) -> Result<String, AppError>`

- [ ] **Step 1: Write failing tests for `store.rs` and `auth.rs`**

  1. In `store.rs`, add tests:
     - `mem_store_roundtrips_and_deletes_client_and_token`
     - `stored_client_and_token_stay_under_windows_blob_limit` (serializes realistic 200-char Google client/tokens and asserts byte length `< 2000`, well below Windows's 2,560-byte Credential Manager limit)
     - `debug_output_redacts_secrets` (asserts `format!("{client:?}")` and `format!("{token:?}")` do not contain secret/token substrings)
  2. In `auth.rs`, add tests using `MemSecretStore` + ephemeral local `tokio::net::TcpListener` mock token endpoint:
     - `parse_credentials_accepts_installed_and_web_and_rejects_invalid` (checks valid `installed`, valid `web`, missing `client_secret`, empty whitespace `client_id`, invalid JSON)
     - `oauth_loopback_ignores_favicon_and_accepts_valid_callback` (starts `run_oauth_login`, captures `auth_url` in `open_url` closure, extracts `redirect_uri` and `state`, sends `GET /favicon.ico` first, then `GET /?code=abc&state=<state>`, verifies code exchange returns `StoredToken`)
     - `oauth_loopback_rejects_csrf_state_mismatch` (sends `GET /?code=abc&state=wrong`, expects HTTP 400 and error)
     - `oauth_loopback_cancels_immediately_on_cancel_signal` (triggers `cancel_tx.send(())`, asserts `run_oauth_login` finishes in `< 1s` with cancel error)
     - `token_manager_preserves_refresh_token_when_omitted_by_google` (seeds expired token with `refresh_token: Some("orig-rt")`, mock token server returns `{ "access_token": "new-at", "expires_in": 3600 }` with NO `refresh_token`, asserts `get_access_token()` returns `"new-at"` and stored token still has `refresh_token == Some("orig-rt")`)
     - `token_manager_serializes_concurrent_refreshes` (spawns 5 concurrent `get_access_token()` calls against expired token, asserts mock token endpoint received exactly `1` POST request and all 5 callers received `"new-at"`)

- [ ] **Step 2: Run `cargo test` to verify new tests fail**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test --lib store auth
  ```
  Expected: FAIL on stub implementations.

- [ ] **Step 3: Implement `store.rs` and `auth.rs`**

  1. In `store.rs`: implement manual `fmt::Debug` redacting secrets, `KeyringSecretStore` mapping `keyring::Error::NoEntry` to `Ok(None)` (and on `delete_*`, treating `NoEntry` as `Ok(())`), and `MemSecretStore` backed by `std::sync::Mutex`.
  2. In `auth.rs`:
     - `parse_credentials_json`: parses `serde_json::Value`, checks `installed` then `web`, trims `client_id` & `client_secret`, rejects empty/missing with Indonesian message matching `lib/auth.js`.
     - `run_oauth_login`: binds `127.0.0.1:0`, generates 32 random bytes hex `state` via `rand::rngs::OsRng`, builds `AUTH_URL` with `SCOPE`, calls `open_url(auth_url)`, loops accepting TCP connections inside `tokio::select!` with `timeout` and `cancel_rx`; parses HTTP request line (`GET <path>`), ignores requests lacking both `code` and `error` (such as `/favicon.ico`) by replying `HTTP/1.1 204 No Content`, validates `state` strictly (rejecting mismatch with `400 Bad Request` and returning `Err`), replies with UTF-8 HTML (`Login berhasil ✅ Tab ini boleh ditutup.`), drops listener, POSTs form-encoded authorization code exchange to `token_url`, computes `expires_at = now_ms + (expires_in - 60) * 1000`.
     - `TokenManager`: checks `now_ms < token.expires_at`; when expired, locks `tokio::sync::Mutex<()>`, reloads token (double-checked locking so waiting callers reuse the refreshed token), refreshes with `grant_type=refresh_token`, preserves prior `refresh_token` if absent in response, persists via `store.save_token`, and returns `Sesi habis. Klik Login ulang untuk masuk lagi.` on refresh failure without echoing secrets.

- [ ] **Step 4: Run `cargo test` to verify all tests pass**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test
  ```
  Expected: All `query`, `store`, and `auth` tests pass.

- [ ] **Step 5: Commit Task 2**

  ```powershell
  Set-Location 'e:\Projects\gmail-cleaner'; git add src-tauri/src/store.rs src-tauri/src/auth.rs src-tauri/src/lib.rs; git commit -m "feat(desktop): add Windows Credential Manager store and hardened OAuth module"
  ```

---

### Task 3: Gmail API Client (`gmail.rs`)

**Files:**
- Create: `src-tauri/src/gmail.rs`
- Modify: `src-tauri/src/lib.rs` (export `pub mod gmail;`)

**Interfaces:**
- Consumes: `crate::error::AppError`, `crate::auth::TokenManager`
- Produces in `gmail.rs`:
  - `pub const GMAIL_API_BASE: &str = "https://gmail.googleapis.com/gmail/v1/users/me";`
  - `pub struct EmailMeta { pub id: String, pub from: String, pub subject: String, pub date: String }` (`Debug`, `Clone`, `Serialize`, `Deserialize`, `PartialEq`, `Eq`)
  - `#[async_trait] pub trait GmailApi: Send + Sync`:
    - `async fn list_ids(&self, query: &str) -> Result<Vec<String>, AppError>`
    - `async fn get_meta(&self, id: &str) -> Result<EmailMeta, AppError>`
    - `async fn trash(&self, id: &str) -> Result<(), AppError>`
    - `async fn untrash(&self, id: &str) -> Result<(), AppError>`
  - `pub struct HttpGmailClient` with constructors `new(tokens: Arc<TokenManager>, http: reqwest::Client)` and `with_base_url(tokens: Arc<TokenManager>, http: reqwest::Client, base_url: impl Into<String>, base_backoff: std::time::Duration)`
  - `pub async fn map_limit<T, U, F, Fut>(items: Vec<T>, limit: usize, f: F) -> Result<Vec<U>, AppError>` preserving input order and bounding concurrent futures to `limit.max(1)`

- [ ] **Step 1: Write failing tests in `src-tauri/src/gmail.rs`**

  Using a tiny local `tokio::net::TcpListener` fake Gmail HTTP server + `MemSecretStore` seeded with a non-expired token (`"TOKEN"`), write tests:
  - `list_ids_follows_pagination_with_bearer_header` (page 1 returns `["a", "b"]` + `nextPageToken: "p2"`, page 2 returns `["c"]`; asserts `q=older_than:3y`, `maxResults=500`, `Authorization: Bearer TOKEN`, result `["a", "b", "c"]`)
  - `get_meta_extracts_headers_and_defaults_missing_date` (`From`, `Subject` present, `Date` missing -> `""`, case-insensitive header name match)
  - `trash_and_untrash_hit_expected_post_endpoints` (`POST /messages/id1/trash`, `POST /messages/id1/untrash` — never `/delete`)
  - `four_xx_fails_immediately_without_retry` (`403` fails on call 1, total calls == 1)
  - `retries_429_and_500_with_backoff_until_success` (fails with `429`, then `503`, then `200`; total calls == 3, succeeds quickly with `base_backoff = Duration::from_millis(5)`)
  - `map_limit_bounds_concurrency_and_preserves_order` (6 items, `limit = 2`, verifies max concurrent `== 2`, output `[10, 20, 30, 40, 50, 60]`, and empty input returns `Ok(vec![])`)

- [ ] **Step 2: Run `cargo test gmail` to verify tests fail**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test gmail
  ```
  Expected: FAIL on stub implementation.

- [ ] **Step 3: Implement `HttpGmailClient` and `map_limit` in `src-tauri/src/gmail.rs`**

  - Retry loop up to 5 retries on status `429` or `>= 500`, respecting numeric `Retry-After` header (clamped to `<= 30s`) or `base_backoff * 2^attempt` (production `base_backoff = Duration::from_secs(1)`).
  - Never expose Bearer token in error strings.
  - `map_limit`: uses `Arc<tokio::sync::Semaphore>` with `limit.max(1)` permits, collects `(index, result)` or uses indexed slots so output order always matches input order and aborts/returns first error cleanly.

- [ ] **Step 4: Run `cargo test gmail` to verify all tests pass**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test gmail
  ```
  Expected: All 6 `gmail::tests::*` pass.

- [ ] **Step 5: Commit Task 3**

  ```powershell
  Set-Location 'e:\Projects\gmail-cleaner'; git add src-tauri/src/gmail.rs src-tauri/src/lib.rs; git commit -m "feat(desktop): add async Gmail API client with retry backoff and concurrency limit"
  ```

---

### Task 4: Restore Logs (`logs.rs`) & Background Job Engine (`jobs.rs`)

**Files:**
- Create: `src-tauri/src/logs.rs`
- Create: `src-tauri/src/jobs.rs`
- Modify: `src-tauri/src/lib.rs` (export `pub mod logs; pub mod jobs;`)

**Interfaces:**
- Consumes: `crate::error::AppError`, `crate::query::{build_query, Filters}`, `crate::store::SecretStore`, `crate::gmail::{EmailMeta, GmailApi, map_limit}`
- Produces in `logs.rs`:
  - `pub struct TrashLogFile { pub query: String, pub ids: Vec<String> }` (`Serialize`, `Deserialize`)
  - `pub struct LogSummary { pub file: String, pub query: String, pub count: usize }` (`Serialize`, `Deserialize`)
  - `pub fn is_valid_log_name(file: &str) -> bool` (matches `^trash-[A-Za-z0-9_-]+\.json$` with no path separators)
  - `pub fn write_trash_log(log_dir: &Path, query: &str, ids: &[String]) -> Result<String, AppError>` (returns filename only, e.g. `trash-2026-12-12T08-00-00-000Z.json`)
  - `pub fn read_trash_log(log_dir: &Path, file: &str) -> Result<TrashLogFile, AppError>`
  - `pub fn list_logs(log_dir: &Path) -> Result<Vec<LogSummary>, AppError>` (reverse-sorted, skips corrupt JSON files)
- Produces in `jobs.rs`:
  - `pub struct LoginState { pub running: bool, pub error: Option<String> }` (`Clone`, `Default`, `Serialize`)
  - `pub struct JobSnapshot { pub id: u64, #[serde(rename = "type")] pub job_type: String, pub total: usize, pub done: usize, pub status: String, pub error: Option<String>, #[serde(rename = "logFile")] pub log_file: String }` (`Clone`, `Serialize`)
  - `pub struct StatusResponse { pub credentials: bool, #[serde(rename = "loggedIn")] pub logged_in: bool, pub login: LoginState, pub job: Option<JobSnapshot> }` (`Serialize`)
  - `pub struct PreviewResponse { pub query: String, pub count: usize, pub sample: Vec<EmailMeta> }` (`Serialize`)
  - `pub struct JobResponse { pub job: JobSnapshot }` (`Serialize`)
  - `pub struct LogsResponse { pub logs: Vec<LogSummary> }` (`Serialize`)
  - `pub type ProgressSink = Arc<dyn Fn(&JobSnapshot) + Send + Sync>;`
  - `pub trait GmailFactory: Send + Sync { fn build(&self) -> Result<Arc<dyn GmailApi>, AppError>; }`
  - `pub struct CleanerService` with methods:
    - `pub fn status(&self) -> Result<StatusResponse, AppError>`
    - `pub fn is_job_running(&self) -> Option<(usize, usize)>` (returns `Some((done, total))` if active)
    - `pub async fn preview(&self, filters: Filters, show: Option<usize>) -> Result<PreviewResponse, AppError>`
    - `pub async fn start_trash(&self, filters: Filters, limit: Option<usize>, confirm: String) -> Result<JobResponse, AppError>`
    - `pub async fn start_restore(&self, file: String) -> Result<JobResponse, AppError>`
    - `pub fn list_logs(&self) -> Result<LogsResponse, AppError>`
    - `pub fn clear_credentials(&self, include_client: bool) -> Result<(), AppError>`

- [ ] **Step 1: Write failing tests in `logs.rs` and `jobs.rs`**

  1. In `logs.rs` (using `tempfile::tempdir()`):
     - `write_read_and_list_logs_sorted_newest_first`
     - `restore_rejects_path_traversal_and_list_logs_skips_corrupt_json` (verifies `is_valid_log_name("../token.json") == false`, `is_valid_log_name("sub/trash-1.json") == false`, `is_valid_log_name("sub\\trash-1.json") == false`, `read_trash_log` returns error, and a corrupt `trash-bad.json` in `log_dir` is skipped by `list_logs` while valid logs still return)
  2. In `jobs.rs` (using `FakeGmail` implementing `GmailApi` + `MemSecretStore` + `tempfile::tempdir()`):
     - `preview_returns_protected_query_count_and_clamped_sample` (`show = Some(2)` returns 2 of 3; `show = Some(500)` clamps to 100; empty filters rejected)
     - `trash_rejects_confirm_mismatch_with_count_and_does_not_trash_or_write_log` (`confirm = "99"` when count is 3 -> `err.count == Some(3)`, `trashed.is_empty()`, `log_dir` empty)
     - `trash_with_limit_writes_log_trashes_subset_and_restore_untrashes_same_ids` (parity with `test/server.test.js` lines 84–99; verifies `ProgressSink` receives updates and final `status == "done"`)
     - `rejects_concurrent_job_and_clear_credentials_while_running` (using a slow `FakeGmail` blocked on a `Notify`, verifies second `start_trash`, `start_restore`, and `clear_credentials` all fail with busy error while job is running)
     - `partial_trash_failure_marks_job_error_and_preserves_log` (failing on 2nd ID sets `job.status == "error"`, `job.done == 1`, and restore log file still exists with all target IDs)

- [ ] **Step 2: Run `cargo test logs jobs` to verify tests fail**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test logs jobs
  ```
  Expected: FAIL on stub implementations.

- [ ] **Step 3: Implement `logs.rs` and `jobs.rs`**

  - `logs.rs`: format UTC timestamp via `chrono::Utc::now().format("trash-%Y-%m-%dT%H-%M-%S-%3fZ.json")`; create `log_dir` lazily on write; validate filename strictly before joining path.
  - `jobs.rs`: enforce single-active-job check before mutating or starting jobs; write restore log strictly before spawning background trash task; process items with `CONCURRENCY = 5` (updating `done` under lock and calling `ProgressSink` after each item and on completion/error); `clear_credentials` deletes token (and client if `include_client` is true) only when no job is running.

- [ ] **Step 4: Run `cargo test` to verify all tests pass**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test
  ```
  Expected: All `query`, `store`, `auth`, `gmail`, `logs`, and `jobs` tests pass.

- [ ] **Step 5: Commit Task 4**

  ```powershell
  Set-Location 'e:\Projects\gmail-cleaner'; git add src-tauri/src/logs.rs src-tauri/src/jobs.rs src-tauri/src/lib.rs; git commit -m "feat(desktop): add safe restore log manager and background job engine"
  ```

---

### Task 5: Tauri IPC Commands (`commands.rs`), App Shell (`lib.rs`, `main.rs`) & Close Guard

**Files:**
- Create: `src-tauri/src/commands.rs`
- Modify: `src-tauri/src/lib.rs`
- Modify: `src-tauri/src/main.rs`

**Interfaces:**
- Consumes: `crate::error::AppError`, `crate::query::Filters`, `crate::store::{KeyringSecretStore, SecretStore}`, `crate::auth::{parse_credentials_json, run_oauth_login, TokenManager, TOKEN_URL}`, `crate::gmail::HttpGmailClient`, `crate::jobs::*`
- Produces in `commands.rs`:
  - `pub fn validate_external_url(raw: &str) -> Result<url::Url, AppError>` (allowlist: `https` only; host `github.com` with path starting `/BagusSedana/gmail-cleaner`, or host `console.cloud.google.com`)
  - `pub struct AppState` managing `CleanerService`, `SecretStore`, `reqwest::Client`, and `login_cancel: Mutex<Option<oneshot::Sender<()>>>`
  - Tauri commands registered in `lib.rs`:
    1. `get_status`
    2. `import_credentials` (opens native `*.json` file dialog via `tauri_plugin_dialog::DialogExt`, reads file in Rust, parses with `parse_credentials_json`, saves client to `SecretStore`, deletes stale token, returns `{ imported: bool }`)
    3. `clear_credentials(include_client: bool)` (returns `{ cleared: true }`)
    4. `start_login` (spawns `run_oauth_login` opening Google auth URL via `tauri_plugin_opener::OpenerExt`, saves token to `SecretStore`, updates `LoginState`, returns `{ started: true }`)
    5. `cancel_login` (fires `login_cancel` sender if running, resets `LoginState`, returns `{ cancelled: bool }`)
    6. `preview_emails(filters: Filters, show: Option<usize>)`
    7. `trash_emails(filters: Filters, limit: Option<usize>, confirm: String)`
    8. `restore_emails(file: String)`
    9. `get_logs`
    10. `open_external_url(url: String)` (validates with `validate_external_url`, opens via `tauri_plugin_opener::OpenerExt`)

- [ ] **Step 1: Write failing unit tests in `src-tauri/src/commands.rs`**

  Add tests for `validate_external_url` and `import_credentials_from_str` helper:
  - `open_external_url_allows_only_expected_https_targets`:
    - Allows `"https://github.com/BagusSedana/gmail-cleaner#-faq"`, `"https://github.com/BagusSedana/gmail-cleaner#%EF%B8%8F-setup-google-sekali-aja-10-menit"`, `"https://console.cloud.google.com/"`
    - Rejects `"http://github.com/BagusSedana/gmail-cleaner"`, `"https://evil.example/"`, `"https://github.com/other/repo"`, `"javascript:alert(1)"`, `"file:///C:/Windows/win.ini"`
  - `importing_new_credentials_clears_stale_token`:
    - Seeds `MemSecretStore` with an existing `OAuthClient` + `StoredToken`, runs helper with a new valid `credentials.json`, asserts new client is saved and old `StoredToken` was deleted (`load_token() == Ok(None)`).

- [ ] **Step 2: Run `cargo test commands` to verify tests fail**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test commands
  ```
  Expected: FAIL on missing implementations.

- [ ] **Step 3: Implement `commands.rs`, `lib.rs`, and `main.rs`**

  1. Implement `commands.rs` with all 10 `#[tauri::command]` handlers and pure testable helpers (`validate_external_url`, `save_imported_credentials`).
  2. In `lib.rs`:
     - Wire `tauri::Builder::default()` with:
       - `tauri_plugin_single_instance::init` (focuses & unminimizes `"main"` window on second launch)
       - `tauri_plugin_dialog::init()`
       - `tauri_plugin_opener::init()`
     - In `.setup(|app| ...)`:
       - Resolve `app.path().app_data_dir()?.join("logs")`.
       - Build shared `reqwest::Client::builder().https_only(true).build()?`.
       - Create `ProgressSink` emitting `"job-progress"` event on `app_handle`.
       - Register managed `AppState`.
       - Clamp `"main"` window size to active monitor's `work_area` if `work_area` (in logical pixels) is smaller than `1440 × 860`, and re-center.
     - In `.on_window_event(|window, event| ...)`:
       - On `WindowEvent::CloseRequested { api, .. }`: check `state.service.is_job_running()`. If `Some((done, total))`, call `api.prevent_close()`, spawn native blocking confirmation dialog via `window.dialog().message(format!("Proses masih berjalan ({done} dari {total} email). Tetap tutup aplikasi?")).title("gmail-cleaner").buttons(MessageDialogButtons::OkCancelCustom("Tetap tutup".into(), "Lanjutkan".into())).show(...)`; if user confirms `"Tetap tutup"`, call `window.destroy()`.
     - Register all 10 commands in `tauri::generate_handler![...]`.
  3. In `main.rs`: `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` calling `gmail_cleaner_lib::run()`.

- [ ] **Step 4: Run `cargo test` and `cargo check` to verify everything compiles and passes**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test; cargo check
  ```
  Expected: All Rust tests pass and `cargo check` exits 0 with zero errors.

- [ ] **Step 5: Commit Task 5**

  ```powershell
  Set-Location 'e:\Projects\gmail-cleaner'; git add src-tauri/src/commands.rs src-tauri/src/lib.rs src-tauri/src/main.rs; git commit -m "feat(desktop): wire Tauri IPC commands, single-instance, monitor clamp, and close guard"
  ```

---

### Task 6: Shared Dual-Mode UI Adapter (`ui/index.html`)

**Files:**
- Modify: `ui/index.html`

**Interfaces:**
- Consumes: Tauri global `window.__TAURI__.core.invoke` + `window.__TAURI__.event.listen` (when in Tauri desktop app) OR existing HTTP `/api/*` endpoints (when in `node cli.js ui`)
- Produces: Single `ui/index.html` working identically in both runtimes with zero visual change to `assets/ui-desktop.png` in the connected state

- [ ] **Step 1: Verify baseline Node test suite passes before touching `ui/index.html`**

  Run:
  ```powershell
  Set-Location 'e:\Projects\gmail-cleaner'; node --test
  ```
  Expected: `pass 18`, `fail 0`.

- [ ] **Step 2: Add minimal dual-mode desktop support to `ui/index.html`**

  Keep all existing CSS, layout, and DOM structure identical to `assets/ui-desktop.png`, making only surgical additions:
  1. Add SVG `<symbol id="i-logout" viewBox="0 0 24 24"><path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4M16 17l5-5-5-5M21 12H9"/></symbol>` to the hidden SVG sprite.
  2. In `<nav class="rail">`, right above the `?` help link, add `<button type="button" id="logoutRailBtn" class="circle-btn" style="width:44px;height:44px;border:0" hidden aria-label="Keluar & ganti credentials" title="Keluar & ganti credentials"><svg class="icon"><use href="#i-logout"/></svg></button>` (hidden in Node mode and when not logged in; shown only in Tauri mode when logged in, using the exact 44×44 white circle rail style).
  3. In `<div class="account">`, add `<button id="credsBtn" class="btn ghost small" hidden>Ganti credentials</button>` (only shown in Tauri mode when `s.credentials && !s.loggedIn && !s.login.running` — NEVER shown in the connected state or Node mode).
  4. Update `api(path, body)` in `<script>`:
     - Detect `const IS_TAURI = Boolean(window.__TAURI__?.core?.invoke);`
     - When `IS_TAURI`, map:
       - `'GET /api/status'` -> `invoke('get_status')`
       - `'POST /api/login'` -> `invoke('start_login')`
       - `'POST /api/preview'` -> `invoke('preview_emails', { filters: body.filters, show: body.show })`
       - `'POST /api/trash'` -> `invoke('trash_emails', { filters: body.filters, limit: Number(body.limit) || null, confirm: String(body.confirm ?? '') })`
       - `'POST /api/restore'` -> `invoke('restore_emails', { file: body.file })`
       - `'GET /api/logs'` -> `invoke('get_logs')`
     - Normalize rejected Tauri `AppError` object (`{ error, count }`) into `Object.assign(new Error(err.error || String(err)), err)` so existing UI error handlers work identically.
  5. Update `refreshStatus()` and header button handlers for Tauri mode:
     - `!s.credentials`: in Tauri mode, keep warning pill + show `#loginBtn` with text `'Pilih credentials.json'` and action `invoke('import_credentials')` followed by `refreshStatus()`.
     - `s.login.running`: in Tauri mode, show `#loginBtn` with text `'Batal'` and action `invoke('cancel_login')` followed by `refreshStatus()`.
     - `!s.loggedIn`: show `#loginBtn` (`'Login Google'`) + in Tauri mode show `#credsBtn` (`'Ganti credentials'` -> `invoke('import_credentials')`).
     - `s.loggedIn`: hide `#credsBtn`, keep exact header (`Tersambung ke Gmail` + `Login ulang`), and in Tauri mode unhide `#logoutRailBtn` (asks `confirm('Keluar dari akun Gmail di aplikasi ini?')` -> `invoke('clear_credentials', { includeClient: false })` -> `refreshStatus()`).
  6. In Tauri mode:
     - Intercept clicks on external `a[target="_blank"]` links (including dynamically rendered `Cara setup` link in `#status`) to call `e.preventDefault(); invoke('open_external_url', { url: a.href })`.
     - Subscribe to `window.__TAURI__.event.listen('job-progress', ({ payload }) => applyJobUpdate(payload))` so the progress bar updates smoothly in real time (while retaining polling fallback in `watchJob()` and changing the disconnect error message when `IS_TAURI` so it does not mention `node cli.js ui`).

- [ ] **Step 3: Verify Node tests and Rust tests both pass**

  Run:
  ```powershell
  Set-Location 'e:\Projects\gmail-cleaner'; node --test; $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo test
  ```
  Expected: `node --test` reports `pass 18, fail 0`, and `cargo test` reports all Rust tests pass.

- [ ] **Step 4: Commit Task 6**

  ```powershell
  Set-Location 'e:\Projects\gmail-cleaner'; git add ui/index.html; git commit -m "feat(ui): add dual-mode Tauri IPC adapter preserving Node web UI"
  ```

---

### Task 7: Hardened Release Build, Desktop Smoke Test, README Update & Git Push

**Files:**
- Modify: `README.md`

**Interfaces:**
- Consumes: Complete `src-tauri/` app and `ui/index.html`
- Produces: Hardened standalone `src-tauri/target/release/gmail-cleaner.exe` (plus Windows installer if `@tauri-apps/cli` bundler succeeds), updated `README.md`, verified clean git commit & push to `origin/main`

- [ ] **Step 1: Update `README.md`**

  Add a concise **"Aplikasi Desktop (Windows / Rust)"** section documenting:
  - Building the standalone desktop app (`cargo build --release` in `src-tauri`, or installer bundling)
  - Desktop security highlights (no local HTTP server port, Windows Credential Manager storage, native `Pilih credentials.json` dialog, DevTools disabled in release)
  - Updated project structure tree showing `src-tauri/` alongside existing Node CLI files.

- [ ] **Step 2: Build hardened release binary (and Windows installer bundle)**

  Run:
  ```powershell
  $env:PATH = "C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:PATH"; Set-Location 'e:\Projects\gmail-cleaner\src-tauri'; cargo build --release
  ```
  Expected: Exits 0 and produces `e:\Projects\gmail-cleaner\src-tauri\target\release\gmail-cleaner.exe`.
  Then optionally build Windows installer bundle via `npx --yes @tauri-apps/cli@2 build` (from `e:\Projects\gmail-cleaner`) to produce NSIS `.exe` / `.msi` installer without adding any npm dependency to `package.json`.

- [ ] **Step 3: Run full automated test suites & desktop runtime smoke test**

  1. Run `node --test` (expect 18/18 pass) and `cargo test` (expect 100% pass).
  2. Launch `e:\Projects\gmail-cleaner\src-tauri\target\release\gmail-cleaner.exe` briefly and verify:
     - Process starts and stays alive cleanly (no panic/crash).
     - `Get-NetTCPConnection -OwningProcess <pid>` shows zero listening TCP sockets (confirming no persistent local HTTP server is opened).
     - Visually verify the rendered app window (or confirm it opens ready for the user).
  3. Stop any stale Node `cli.js ui` background process if no longer needed (or leave only the Rust desktop app running for the user to try!).

- [ ] **Step 4: Commit README, verify clean git status, and push to `origin/main`**

  Run:
  ```powershell
  Set-Location 'e:\Projects\gmail-cleaner'; git add README.md; git commit -m "docs: tambah panduan aplikasi desktop Rust (Tauri v2)"; git status; git log -n 8 --oneline
  ```
  Verify zero secrets (`credentials.json`, `token.json`, `logs/`) and zero build artifacts (`src-tauri/target`) are staged/tracked, then push to `origin/main` (`git push origin main`) and confirm remote updated cleanly.
