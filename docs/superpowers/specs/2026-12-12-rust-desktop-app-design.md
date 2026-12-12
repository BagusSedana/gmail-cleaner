# Design Spec: gmail-cleaner Rust Desktop App (Tauri v2)

**Date:** 2026-12-12  
**Repository:** `e:\Projects\gmail-cleaner` (`https://github.com/BagusSedana/gmail-cleaner.git`)  
**Status:** Ready for user approval (builder check complete)

---

## 1. Intent & Why

Today, `gmail-cleaner` runs via Node.js (`node cli.js ui`), which requires opening a terminal, having Node.js 20+ installed, manually placing `credentials.json` in the repository folder, and accessing a local HTTP server (`http://127.0.0.1:3737`) in a browser tab.

The user wants `gmail-cleaner` packaged as a **standalone, fast, modern Rust desktop application** inside the same repository so it can be launched directly as a native desktop app—with the **exact same visual design and UX** shown in `assets/ui-desktop.png`—while strengthening local security against tampering, local HTTP attacks, and plaintext token exposure, and without breaking the existing Node.js CLI.

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
1. **100% Visual & Functional Parity with `assets/ui-desktop.png`:**
   - Single-screen 3-column desktop dashboard (`Pilih email` + quick recipes, `Email cocok` + `Pengirim terbanyak` donut + `Hasil preview` table, `Buang ke Trash` typed-number lock + `Riwayat` restore list), plus responsive layout when resized narrower.
   - All existing workflows: Google OAuth login, filter & quick recipes, preview with count + top-senders donut + 50-row sample table, optional `--limit` trial mode, exact typed-number confirmation lock, background trash job with progress bar, restore log creation, and one-click restore from history.
2. **Standalone Rust Desktop Binary (No Node.js Runtime Needed):**
   - Full Rust port of all backend modules (`query`, `auth`, `gmail`, `jobs`, `logs`) compiled into a native Tauri v2 desktop executable and Windows installer (`.exe` / NSIS or `.msi`).
   - Fast startup, responsive GPU-rendered WebView2 UI, and async parallel Gmail API operations (`tokio` + `reqwest` + `rustls`).
3. **Stronger Local Security & Release Hardening:**
   - **No persistent local HTTP server** for the app UI (pure Tauri v2 IPC + Capabilities ACL).
   - **OAuth credentials and tokens stored in Windows Credential Manager** (OS credential store), never saved as plaintext `credentials.json` or `token.json` files by the desktop app.
   - **In-app native file dialog** to import `credentials.json` (validates structure, extracts only `client_id` & `client_secret`, saves securely to Windows Credential Manager).
   - **All safety invariants enforced in Rust:** `-is:starred -is:important` protection always appended, minimum one filter required, scope locked to `gmail.modify` (cannot permanently delete), server/Rust-side count re-verification on trash confirmation, strict log filename validation against path traversal, and OAuth `state` CSRF validation + timeout on the temporary login callback server.
   - **Release build hardening:** `LTO`, `strip`, `panic = "abort"`, DevTools disabled in release builds, embedded compressed frontend assets (no loose `.html` files in install dir), strict CSP (`connect-src 'self'`, blocking all external origins), and single-instance enforcement.
4. **Single-Repo Harmony:**
   - Lives in `e:\Projects\gmail-cleaner` alongside the existing Node.js CLI (`cli.js`, `lib/`, `test/`).
   - Shares `ui/index.html` as the single source of truth so visual changes stay synchronized and all 18 existing Node tests (`node --test`) continue passing.
   - Zero npm dependencies introduced to the root project.
   - Push to `origin/main` only after build, tests, and runtime behavior are verified normal.

### Non-Goals
- Multi-account management / switching multiple Gmail accounts simultaneously.
- Support for non-Gmail providers (Outlook, Yahoo, IMAP).
- Permanent email deletion (`messages.delete` or `https://mail.google.com/` scope).
- Cloud backend, telemetry, auto-updater server, or bundled OAuth client secrets (each user still uses their own Google Cloud OAuth `credentials.json`).
- Redesigning the visual layout or adding heavy desktop chrome (system tray, scheduled background cleanup, custom titlebar) unless requested later.

### Anti-Goals (Failure Conditions Even If It Compiles)
- Visual drift from `assets/ui-desktop.png` (broken 3-column desktop fit, missing donut chart, broken typed-number ghost lock, or cluttered extra buttons in the connected state).
- Leaving an open `127.0.0.1` HTTP server running for app API calls.
- Exposing OAuth tokens or client secrets to WebView JS, logs, or error messages.
- Breaking `node cli.js ui`, `node cli.js preview/trash/restore`, or any of the 18 existing Node tests.
- Requiring Node.js to be installed on the user's machine to run the built Rust `.exe`.

---

## 3. Constraints

- **Platform & Toolchain:** Windows (x86_64 MSVC), Rust `1.100.1` / Cargo `1.100.1` installed at `C:\Users\Administrator\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin` (note: calling toolchain binaries directly via `PATH` avoids `rustup` proxy hangs in non-interactive shells). PowerShell execution policy blocks `.ps1` shims (`npm.ps1`), so run `node --test`, `cargo`, etc. directly.
- **No Frontend Build Pipeline Required:** `ui/index.html` is plain HTML/CSS/JS with zero dependencies. Tauri v2 must consume `../ui` directly (`frontendDist: "../ui"`, `withGlobalTauri: true`) without requiring Vite, Webpack, or `npm install`.
- **Windows Credential Manager Blob Limit (~2,560 bytes):** Do not store the entire raw `credentials.json` or oversized payloads in a single Windows Credential entry. Store compact JSON containing only required fields:
  - `oauth_client`: `{"client_id":"...","client_secret":"..."}` (~180 bytes)
  - `oauth_token`: `{"access_token":"...","refresh_token":"...","expires_at":...}` (~500–800 bytes)
- **Desktop Layout Breakpoint:** `ui/index.html` activates the 3-column fit-to-screen desktop layout at `@media (min-width: 1180px) and (min-height: 680px)`, and enters a compact mode (hiding the subtitle and shrinking the heading/donut) at `@media (max-height: 820px)`. Because `assets/ui-desktop.png` is captured at `1440 × 860` logical pixels (`2880 × 1720 @ 2x`), the default app window size must be **`1440 × 860`** (strictly above `820px` height) so the full screenshot layout renders verbatim—clamped at startup to the active monitor's available work area so smaller/scaled screens never clip off-screen.
- **Git Hygiene:** Never commit `credentials.json`, `token.json`, `logs/`, or `src-tauri/target/`.

---

## 4. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **1. Tauri v2 + Pure Rust Backend + Hardening** | Native desktop window (WebView2) embedding `ui/index.html`; entire backend (`query`, `auth`, `gmail`, `store`, `logs`, `jobs`) ported to Rust via Tauri v2 IPC commands + Windows Credential Manager + release hardening. | Relies on built-in Windows WebView2; initial Cargo compile takes ~1–2 min. Gives **100% pixel-exact UI parity**, no open local HTTP port, native file dialog, Windows Credential Manager, small fast binary, and Windows installer bundling. | **Chosen by user** |
| **2. Minimal Rust (`tao` + `wry`) + Local Rust HTTP Server** | Port backend to Rust and serve `ui/index.html` over local `127.0.0.1` HTTP server inside a thin WebView2 window. | Fewer crates, minimal JS change, but keeps a local HTTP attack surface and lacks Tauri's bundler, Capabilities ACL, and native dialog plugins. | Rejected |
| **3. Pure Native Rust GUI (`iced` / `egui`)** | Rewrite both backend and entire UI from scratch in Rust without WebView. | UI also compiles to native machine code with zero WebView dependency, but very hard to match `assets/ui-desktop.png` pixel-for-pixel, significantly longer build time, and splits UI into two separate codebases. | Rejected |
| **4. Rust Wrapper Spawning Node.js** | Thin desktop shell launching `node cli.js ui` underneath. | Still requires Node.js runtime or ~80 MB bundled Node binary; weak security posture and unnecessary since backend is ~300 LOC. | Dropped |

---

## 5. User Decisions (Locked In)

1. **Architecture:** Tauri v2 (latest 2.x) + Pure Rust backend + release hardening (`LTO`, `strip`, DevTools disabled in release, strict CSP, no persistent local HTTP port).
2. **Visual Design:** Identical to `assets/ui-desktop.png`, powered by the shared `ui/index.html`.
3. **Credential & Token Storage:** Windows Credential Manager (`keyring`), with in-app native file picker to import `credentials.json`.
4. **Repository Layout:** Single repository at `e:\Projects\gmail-cleaner`, keeping the existing Node CLI working.
5. **Git Publishing:** Upload/push to user's GitHub (`BagusSedana/gmail-cleaner`) once built, tested, and verified normal.

---

## 6. Architecture & Technical Design

### 6.1 Repository Structure

```text
e:\Projects\gmail-cleaner\
├── cli.js                    # Existing Node CLI (unchanged)
├── lib\                      # Existing Node modules (unchanged)
├── test\                     # Existing 18 Node tests (must stay 18/18 passing)
├── ui\
│   └── index.html            # Shared UI: auto-detects Tauri IPC vs Node HTTP fetch
├── docs\superpowers\specs\
│   └── 2026-12-12-rust-desktop-app-design.md
└── src-tauri\
    ├── Cargo.toml
    ├── Cargo.lock
    ├── build.rs
    ├── tauri.conf.json
    ├── capabilities\
    │   └── default.json
    ├── icons\                # App icon set (.ico, .png) matching gmail-cleaner envelope mark
    └── src\
        ├── main.rs           # Windows subsystem entry point
        ├── lib.rs            # Tauri app builder, single-instance, plugins, state, commands
        ├── error.rs          # Typed AppError -> JSON { error, count? }
        ├── query.rs          # Filter validation + Gmail search query builder + PROTECT suffix
        ├── store.rs          # SecretStore trait + KeyringSecretStore + MemSecretStore (tests)
        ├── auth.rs           # OAuth client parser, loopback OAuth + state CSRF + token auto-refresh
        ├── gmail.rs          # Gmail API v1 client (list_ids, get_meta, trash, untrash) + retry + concurrency
        ├── logs.rs           # Safe trash-*.json persistence & listing in AppData\logs
        ├── jobs.rs           # Single-active background job runner (trash / restore) + progress
        └── commands.rs       # Tauri IPC commands + service facade (testable without Tauri runtime)
```

### 6.2 Core Rust Modules

#### `query.rs`
Exact behavioral parity with `lib/query.js`:
- Constant `PROTECT = "-is:starred -is:important"`.
- Allowed categories: `["promotions", "social", "updates", "forums", "primary"]`.
- `Filters` struct (`older_than` deserialized from `"older-than"`, `before`, `category`, `from`, `query` — all `Option<String>`, trimmed; empty strings ignored).
- Validation rules:
  - `older-than`: must match `^\d+[dmy]$` (nonzero/digit check matching JS regex `^\d+[dmy]$`, wait: preserve exact JS regex semantics).
  - `before`: must match `^\d{4}[/-]\d{1,2}[/-]\d{1,2}$`, normalized with `/` (`before:YYYY/MM/DD`).
  - `category`: comma-separated lowercase values, all must be in allowed list; 1 item -> `category:x`, >1 -> `(category:a OR category:b)`.
  - `from`: comma-separated trimmed non-empty values; 1 item -> `from:x`, >1 -> `(from:a OR from:b)`.
  - `query`: wrapped as `(<query>)`.
  - Reject if no filter parts were provided (`"Kasih minimal satu filter: ..."`).
- Always appends ` -is:starred -is:important` at the end.

#### `store.rs`
- Trait `SecretStore: Send + Sync`:
  - `load_client() -> Result<Option<OAuthClient>>`
  - `save_client(&OAuthClient) -> Result<()>`
  - `delete_client() -> Result<()>`
  - `load_token() -> Result<Option<StoredToken>>`
  - `save_token(&StoredToken) -> Result<()>`
  - `delete_token() -> Result<()>`
- `KeyringSecretStore`:
  - Uses `keyring` crate targeting native Windows Credential Manager (`service = "com.bagussedana.gmail-cleaner"`, entries `"oauth_client"` and `"oauth_token"`).
  - Distinguishes `NoEntry` (`Ok(None)`) from actual OS credential errors.
  - Serializes only compact structs (`OAuthClient { client_id, client_secret }` and `StoredToken { access_token, refresh_token, expires_at }`) to stay safely under Windows's 2,560-byte credential blob limit.
- `MemSecretStore`: in-memory `Mutex`-backed implementation for fast deterministic unit/integration tests.

#### `auth.rs`
- Constant `SCOPE = "https://www.googleapis.com/auth/gmail.modify"`.
- Constant `TOKEN_URL = "https://oauth2.googleapis.com/token"`.
- Constant `AUTH_URL = "https://accounts.google.com/o/oauth2/v2/auth"`.
- `parse_credentials_json(raw: &str) -> Result<OAuthClient>`:
  - Parses Google OAuth JSON (`raw["installed"]` or fallback `raw["web"]`), extracts non-empty `client_id` and `client_secret`; returns clear Indonesian error if missing/invalid.
- `run_oauth_login(http, client, open_url_fn, cancel_rx) -> Result<StoredToken>`:
  - Binds ephemeral `tokio::net::TcpListener` on `127.0.0.1:0` (OS-assigned random port, closed immediately once callback completes, is cancelled, or times out).
  - Generates cryptographically random 32-byte hex `state` token (CSRF protection).
  - Builds Google OAuth URL (`client_id`, `redirect_uri`, `response_type=code`, `scope`, `access_type=offline`, `prompt=consent`, `state`).
  - Opens URL in user's default system browser via `tauri-plugin-opener` (NOT inside the WebView).
  - Waits via `tokio::select!` on the ephemeral listener, a 5-minute timeout, and `cancel_rx` (so the user can cancel an abandoned browser login immediately without being locked out for 5 minutes), ignoring unrelated requests like `/favicon.ico` without consuming the callback:
    - Verifies `state` matches exactly; rejects mismatched state with HTTP 400 and error.
    - If `error` param present -> responds with failure HTML and returns cancelled error.
    - If `code` param present -> responds with `<h2>Login berhasil ✅ Tab ini boleh ditutup.</h2>`, closes listener immediately, exchanges `code` at `TOKEN_URL`, computes `expires_at = now_ms + (expires_in - 60) * 1000`, and returns `StoredToken`.
- `TokenManager`:
  - Holds `Arc<dyn SecretStore>`, `reqwest::Client`, and an async `tokio::sync::Mutex<()>` refresh lock so concurrent Gmail requests never race to refresh the same token simultaneously.
  - On `get_access_token()`: loads token; if `now_ms >= expires_at`, acquires refresh lock, re-checks expiration, calls `TOKEN_URL` with `grant_type=refresh_token`, merges refreshed fields (preserving existing `refresh_token` if Google omits it on refresh), persists updated token to `SecretStore`, and returns `access_token`.
  - If refresh fails or no `refresh_token`: returns `"Sesi habis. Klik Login ulang untuk masuk lagi."`.

#### `gmail.rs`
- Trait `GmailApi: Send + Sync` (so `commands.rs` / `jobs.rs` can be thoroughly tested with a fake Gmail client without hitting Google):
  - `list_ids(&self, query: &str) -> Result<Vec<String>>`
  - `get_meta(&self, id: &str) -> Result<EmailMeta>` (`{ id, from, subject, date }`)
  - `trash(&self, id: &str) -> Result<()>`
  - `untrash(&self, id: &str) -> Result<()>`
- `HttpGmailClient` implementing `GmailApi`:
  - Uses shared `reqwest::Client` (TLS via `rustls`, HTTPS-only, configurable base URL for wiremock/local-server unit tests, default `https://gmail.googleapis.com/gmail/v1/users/me`).
  - Retry loop: on HTTP `429` or `>= 500`, retries up to 5 times with exponential backoff (`1s * 2^attempt`, or `Retry-After` seconds clamped reasonably). On other `4xx` (e.g. `401`, `403`, `404`), fails immediately without retrying.
  - `list_ids`: loops `GET /messages?q=...&maxResults=500&pageToken=...` until `nextPageToken` is absent.
  - `get_meta`: `GET /messages/{id}?format=metadata&metadataHeaders=From&metadataHeaders=Subject&metadataHeaders=Date`; extracts headers case-insensitively.
  - `trash`: `POST /messages/{id}/trash` (never `/delete`).
  - `untrash`: `POST /messages/{id}/untrash`.
- Bounded concurrency helper `map_limit(items, limit = 5, fn)` using `tokio::sync::Semaphore` / `futures::stream::buffer_unordered` (or indexed tasks) preserving input order for `preview` samples and bounding concurrent API calls to `5`.

#### `logs.rs`
- Log directory: Tauri `app_data_dir()/logs` (on Windows: `%APPDATA%\com.bagussedana.gmail-cleaner\logs`), created lazily on write.
- Filename pattern: `trash-YYYY-MM-DDTHH-MM-SS-mmmZ.json`, validated strictly on read/restore with regex/function matching `^trash-[A-Za-z0-9_-]+\.json$` (rejects `..`, `/`, `\`, or any non-matching filename).
- JSON schema (100% compatible with Node CLI): `{ "query": "...", "ids": ["..."] }`.
- `list_logs`: lists matching files sorted reverse-alphabetically (newest first), skipping corrupted files cleanly, returning `Vec<{ file, query, count }>`.

#### `jobs.rs` & App State
- `AppState` manages:
  - `store: Arc<dyn SecretStore>`
  - `log_dir: PathBuf`
  - `http: reqwest::Client`
  - `login_state: Arc<Mutex<LoginState>>` (`{ running: bool, error: Option<String> }`) + `login_cancel: Arc<Mutex<Option<tokio::sync::oneshot::Sender<()>>>>`
  - `job_state: Arc<Mutex<Option<JobSnapshot>>>` (`{ id, r#type: "trash"|"restore", total, done, status: "running"|"done"|"error", error, logFile }`)
  - `token_refresh_lock: Arc<tokio::sync::Mutex<()>>`
  - Concurrency limit (`5`).
- Only one `trash` or `restore` job can run at a time; starting another while `status == "running"` returns an error (`"Masih ada proses yang jalan. Tunggu selesai dulu."`).
- **Window close protection while a job is running *(Builder-check call)*:** `lib.rs` hooks `WindowEvent::CloseRequested`. If no job is running, the window closes immediately. If a `trash` or `restore` job is actively running, prevent immediate close and show a native confirmation dialog (`"Proses masih berjalan (X dari Y email). Tetap tutup aplikasi?"`). If the user chooses to stay, the job continues uninterrupted; if the user confirms closing, the window closes cleanly (the pre-written restore log remains intact on disk so any already-trashed emails can still be restored later, and Gmail's `/untrash` endpoint is idempotent for any remaining IDs not yet trashed).
- `trash` workflow:
  1. Ensure no running job.
  2. Build validated Gmail query (including `-is:starred -is:important`).
  3. Re-fetch matching IDs from Gmail API and apply optional `limit`.
  4. Reject if `ids.is_empty()`.
  5. Verify `confirm.trim() == ids.len().to_string()`. If mismatch, return structured error `{ error: "Jumlah email sekarang N, beda sama angka yang kamu ketik. Cek preview lagi ya.", count: N }` without trashing anything.
  6. Write restore log file **before** starting to trash (exact same safety guarantee as Node version).
  7. Spawn background Tokio task executing `gmail.trash(id)` with concurrency 5, updating `done` atomically/under lock (and emitting a Tauri `job-progress` event so the UI updates smoothly in real time, while `get_status` also returns the latest snapshot).
- `restore` workflow:
  1. Ensure no running job.
  2. Validate log filename strictly and load `ids` from `log_dir`.
  3. Spawn background Tokio task executing `gmail.untrash(id)` with concurrency 5, updating progress and status.

### 6.3 Tauri IPC Commands (`commands.rs`)

All commands return `Result<T, AppError>` where `AppError` serializes to `{ "error": string, "count"?: number }` so frontend error handling stays uniform:

| Command | Input | Output | Notes |
|---|---|---|---|
| `get_status` | none | `{ credentials: bool, loggedIn: bool, login: { running, error }, job: Option<JobSnapshot> }` | Checks `SecretStore` presence without exposing secrets |
| `import_credentials` | none | `{ imported: bool }` | Opens native OS file picker (`*.json`) from Rust, reads & validates OAuth client JSON, saves to Windows Credential Manager, and clears any stale `oauth_token` when overwriting an existing client; returns `imported: false` if user cancels dialog |
| `clear_credentials` | `{ includeClient: bool }` | `{ cleared: true }` | Rejects if a job is running; deletes `oauth_token` (and `oauth_client` when `includeClient: true`) from Windows Credential Manager so the user can always log out or replace bad credentials without manually editing Windows Credential Manager *(Builder-check call)* |
| `start_login` | none | `{ started: true }` | Spawns OAuth loopback flow if not already running; opens Google consent page in system browser |
| `cancel_login` | none | `{ cancelled: bool }` | Signals `login_cancel` oneshot channel to immediately close the ephemeral OAuth callback server and reset `login.running = false` *(Builder-check call)* |
| `preview_emails` | `{ filters, show }` | `{ query, count, sample }` | Clamps `show` to `1..=100` (default `20`, UI passes `50`) |
| `trash_emails` | `{ filters, limit, confirm }` | `{ job }` | Re-counts & verifies `confirm` in Rust before writing log & starting background job |
| `restore_emails` | `{ file }` | `{ job }` | Validates filename strictly & starts background restore job |
| `get_logs` | none | `{ logs: [{ file, query, count }] }` | Reads from AppData `logs/` |
| `open_external_url` | `{ url }` | `()` | Strict allowlist: only `https://github.com/BagusSedana/gmail-cleaner...` and `https://console.cloud.google.com...`; opens in system browser |

*(Note: Frontend JS never receives raw `client_id`, `client_secret`, `access_token`, or `refresh_token` from any command.)*

### 6.4 Shared UI (`ui/index.html`) Adapter & Desktop Behavior

`ui/index.html` remains a single self-contained file and visually identical to `assets/ui-desktop.png`:
- **Transport layer:**
  - `const IS_TAURI = Boolean(window.__TAURI__?.core?.invoke);`
  - `api(path, body)` maps the existing 6 endpoints cleanly to the Tauri commands above when `IS_TAURI` is true, and uses the existing `fetch(path, { headers: { 'x-token': TOKEN } })` untouched when running under `node cli.js ui`.
- **Credentials onboarding & lifecycle in Tauri mode only *(Builder-check call)*:**
  - When `IS_TAURI && !s.credentials`: the existing header button (`#loginBtn`, hidden in Node mode when credentials are missing) becomes visible with text **`Pilih credentials.json`** and invokes `import_credentials`. Once imported, status refreshes to `Belum login` + `Login Google`.
  - When `IS_TAURI && s.credentials && s.login.running`: `#loginBtn` stays visible with text **`Batal`** and invokes `cancel_login`, so an accidentally closed browser tab never locks login for 5 minutes.
  - When `IS_TAURI && s.credentials && !s.loggedIn && !s.login.running`: show `Login Google` (`#loginBtn`) plus a subtle secondary `Ganti credentials` button (`btn ghost small`) so a misconfigured `credentials.json` can be replaced with one click.
  - When `IS_TAURI && s.credentials && s.loggedIn`: the top-right header matches `assets/ui-desktop.png` pixel-for-pixel (`Tersambung ke Gmail` + `Login ulang`). To allow disconnecting or replacing `credentials.json` even while connected without cluttering the header, add a single Tauri-only monochrome circle icon button (`hidden` in Node mode) in the bottom-left sidebar rail directly above `?` (tooltip: `Keluar & ganti credentials.json`) that asks confirmation and calls `clear_credentials({ includeClient: false })` (logging out, which immediately surfaces `Ganti credentials` and `Login Google` in the header).
- **Real-time progress:**
  - In Tauri mode, listen to `job-progress` event (if available) alongside polling fallback so the progress bar animates immediately without lag; on error, display desktop-appropriate error text (never `"Jalankan lagi 'node cli.js ui'"`).
- **External links:**
  - In Tauri mode, clicks on external `target="_blank"` help/setup links invoke `open_external_url` so they open in the user's browser instead of navigating inside the WebView.
- **Window configuration (`tauri.conf.json`):**
  - Title: `gmail-cleaner`
  - Identifier: `com.bagussedana.gmail-cleaner`
  - Initial size: **`1440 × 860`** (matches `assets/ui-desktop.png` `2880×1720 @ 2x` and stays strictly above the `max-height: 820px` compact breakpoint), centered, resizable (`minWidth: 900`, `minHeight: 620`). At startup in `lib.rs`, clamp outer window size to the active monitor's available work area if the screen is smaller than `1440 × 860`.

### 6.5 Security & Release Hardening Checklist

1. **No persistent HTTP server:** UI communicates exclusively over Tauri IPC; no port `3737` opened.
2. **Ephemeral OAuth callback hardened:** `127.0.0.1:0` only, cryptographic `state` verification, 5-minute timeout, single-use immediate shutdown.
3. **Secrets isolated to OS Credential Manager:** `oauth_client` and `oauth_token` stored in Windows Credential Manager via `keyring`; zero plaintext secret files written by the app; secrets never serialized to IPC, stdout, or error strings.
4. **Strict Tauri v2 CSP & Capabilities:**
   - CSP blocks all external connections from the WebView (`connect-src 'self'`, `object-src 'none'`, `base-uri 'none'`, `frame-ancestors 'none'`, `form-action 'none'`), allowing only Tauri's local IPC origin.
   - Capabilities grant only minimum required permissions (`core:default`, `dialog:allow-open`, `opener:default`).
   - DevTools NOT compiled/enabled in release builds.
5. **Release Binary Hardening (`Cargo.toml`):**
   - `[profile.release]`: `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`.
   - Single-instance plugin (`tauri-plugin-single-instance`) focuses the existing window if launched twice.
6. **Gmail API Safety Invariants:**
   - Scope hardcoded to `gmail.modify` (cannot permanently delete).
   - `-is:starred -is:important` enforced in Rust `query::build_query`.
   - Count re-verified in Rust before every trash operation; restore log written prior to trashing.

---

## 7. Verification & Acceptance Criteria

1. **Rust Tests (`cargo test`):** All unit and integration tests pass, covering full parity with Node's 18 tests plus OAuth JSON validation, OAuth `state` CSRF validation, retry/backoff on `429`/`5xx`, SecretStore compact serialization, and path traversal rejection.
2. **Existing Node Tests (`node --test`):** All 18 existing Node tests still pass with zero regressions.
3. **Release Build:** Builds cleanly in release mode (`src-tauri` binary + Windows installer bundle via Tauri bundler if available, or verified release `.exe` + installer).
4. **Runtime Smoke Test:** Launch the built Rust desktop app on Windows, confirm:
   - Opens at `1440 × 860` (clamped on smaller displays) with the exact 3-column layout matching `assets/ui-desktop.png` (including subtitle, heading size, and donut proportions).
   - No local HTTP port is left listening.
   - Status shows `Belum ada credentials.json` with working `Pilih credentials.json` button (and if the user imports credentials / logs in, full preview → trash → restore works end-to-end).
5. **Documentation & Git Hygiene:** Update `README.md` (mentioning desktop app build/usage alongside CLI) and `.gitignore` (`src-tauri/target`), verify `git status` has no leaked secrets or build artifacts, and push to `origin/main` once verified normal.

---

## 8. Left to the Builder

- Exact crate versions within Tauri v2 (`tauri = "2"`, `tauri-plugin-dialog = "2"`, `tauri-plugin-opener = "2"`, `tauri-plugin-single-instance = "2"`, `reqwest` with `rustls-tls`, `tokio`, `serde`, `serde_json`, `keyring`, `rand`, `url`, `time`/`chrono`).
- Generating the `src-tauri/icons/` files (`icon.ico`, `32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.png`) cleanly from the app's dark circular envelope mark in `ui/index.html` / `assets/banner.svg`.
- Exact internal structuring of Tauri event emission (`job-progress`) vs status polling, provided progress updates smoothly and works identically across `trash` and `restore`.
- Exact error message wording (keeping friendly Indonesian tone consistent with existing `lib/*.js` and `ui/index.html`).
- Whether to install `tauri-cli` / bundle NSIS installer vs `cargo build --release` (prefer generating full Windows NSIS/MSI installer bundle via Tauri v2 bundler if prerequisites are available, falling back gracefully with clear note if NSIS/WiX is not installed).
