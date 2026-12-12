#![forbid(unsafe_code)]

pub mod auth;
pub mod commands;
pub mod error;
pub mod gmail;
pub mod jobs;
pub mod logs;
pub mod query;
pub mod store;

use crate::commands::AppState;
use crate::store::KeyringSecretStore;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, LogicalSize, Manager, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

const TARGET_WIDTH: f64 = 1440.0;
const TARGET_HEIGHT: f64 = 860.0;
const MIN_WIDTH: f64 = 900.0;
const MIN_HEIGHT: f64 = 620.0;

fn clamp_window_to_monitor(window: &tauri::WebviewWindow) {
    let Ok(Some(monitor)) = window.current_monitor() else {
        return;
    };
    let scale = monitor.scale_factor();
    let work = monitor.work_area().size.to_logical::<f64>(scale);
    let max_w = (work.width - 24.0).max(MIN_WIDTH);
    let max_h = (work.height - 48.0).max(MIN_HEIGHT);
    if TARGET_WIDTH > max_w || TARGET_HEIGHT > max_h {
        let w = TARGET_WIDTH.min(max_w);
        let h = TARGET_HEIGHT.min(max_h);
        let _ = window.set_size(LogicalSize::new(w, h));
        let _ = window.center();
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .setup(|app| {
            let log_dir = app.path().app_data_dir()?.join("logs");
            let http = reqwest::Client::builder()
                .https_only(true)
                .min_tls_version(reqwest::tls::Version::TLS_1_2)
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(15))
                .timeout(Duration::from_secs(30))
                .build()?;

            let app_handle = app.handle().clone();
            let progress_sink = Arc::new(move |snap: &jobs::JobSnapshot| {
                let _ = app_handle.emit("job-progress", snap);
            });

            let state = AppState::new(
                Arc::new(KeyringSecretStore),
                http,
                log_dir,
                progress_sink,
            );
            app.manage(state);

            if let Some(window) = app.get_webview_window("main") {
                clamp_window_to_monitor(&window);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if let Some((done, total)) = state.service.is_job_running() {
                    api.prevent_close();
                    if state
                        .close_prompt_open
                        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                        .is_err()
                    {
                        return;
                    }
                    let flag = state.close_prompt_open.clone();
                    let win = window.clone();
                    window
                        .dialog()
                        .message(format!(
                            "Proses masih berjalan ({done} dari {total} email). Tetap tutup aplikasi?"
                        ))
                        .title("gmail-cleaner")
                        .parent(window)
                        .kind(MessageDialogKind::Warning)
                        .buttons(MessageDialogButtons::OkCancelCustom(
                            "Tetap tutup".into(),
                            "Lanjutkan".into(),
                        ))
                        .show(move |confirmed| {
                            flag.store(false, Ordering::SeqCst);
                            if confirmed {
                                let _ = win.destroy();
                            }
                        });
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_status,
            commands::import_credentials,
            commands::clear_credentials,
            commands::start_login,
            commands::cancel_login,
            commands::preview_emails,
            commands::trash_emails,
            commands::restore_emails,
            commands::get_logs,
            commands::open_external_url,
        ])
        .run(tauri::generate_context!())
        .expect("gagal menjalankan aplikasi gmail-cleaner");
}
