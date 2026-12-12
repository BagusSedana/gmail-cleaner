#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

#[cfg(not(debug_assertions))]
fn scrub_webview_env() {
    // Hapus env var WebView2/DevTools sebelum runtime & thread dimulai,
    // mencegah injeksi --remote-debugging-port atau binary WebView2 palsu.
    for key in [
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
        "WEBVIEW2_USER_DATA_FOLDER",
        "WEBVIEW2_RELEASE_CHANNEL_PREFERENCE",
        "TAURI_DEVTOOLS",
    ] {
        std::env::remove_var(key);
    }
}

fn main() {
    #[cfg(not(debug_assertions))]
    scrub_webview_env();

    gmail_cleaner_lib::run();
}
