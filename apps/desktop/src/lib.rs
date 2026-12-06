mod commands;
mod files;
mod sync;
mod remote;
mod spaces;

use std::sync::Arc;

use tauri::{Emitter, Manager};

use note_core::db;
use crate::spaces::Spaces;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// Release builds have no console, so a crash would just make the window vanish.
/// Show the reason in a message box when the main thread panics (that ends the
/// app; panics in background command tasks don't).
fn show_fatal_errors() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        if std::thread::current().name() != Some("main") {
            return;
        }
        let reason = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("unknown error");
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Note Taker")
            .set_description(format!("Note Taker couldn't continue and has to close.

{reason}"))
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }));
}

/// The portable .zip ships a `portable.txt` next to the exe. That build doesn't
/// update itself: the updater would run the installer and add a second, installed copy.
#[tauri::command]
fn is_portable() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("portable.txt").exists()))
        .unwrap_or(false)
}

/// TLS for remote spaces (reqwest is built without a default crypto provider).
/// rustls 0.23.48 deprecates *ring* for lacking post-quantum key exchange; it
/// stays because sqlx already uses it and aws-lc-rs needs CMake and NASM to build.
#[allow(deprecated)]
pub(crate) fn install_tls_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub fn run() {
    show_fatal_errors();
    install_tls_provider();

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        // Images and files in pages: notetaker-file://<space id>/<file id> (see files.rs).
        .register_asynchronous_uri_scheme_protocol(files::PROTOCOL, |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_string();
            tauri::async_runtime::spawn(async move {
                responder.respond(files::serve(&app, &path).await);
            });
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_spaces,
            commands::create_space,
            commands::update_space,
            commands::remove_space,
            commands::move_space_file,
            commands::test_server_connection,
            commands::create_server_space,
            commands::update_server_space,
            commands::move_space_to_server,
            commands::move_space_to_file,
            commands::test_remote_server,
            commands::create_remote_space,
            commands::update_remote_space,
            commands::move_space_to_remote,
            commands::get_sync_status,
            commands::sync_now,
            is_portable,
            files::upload_attachment,
            files::save_export,
            commands::get_current_user,
            commands::list_workspaces,
            commands::create_workspace,
            commands::list_documents,
            commands::get_document,
            commands::create_document,
            commands::update_document_title,
            commands::archive_document,
            commands::move_document,
            commands::search_documents,
            commands::list_archived_documents,
            commands::restore_document,
            commands::delete_document_permanently,
            commands::get_document_blocks,
            commands::save_document_blocks,
        ])
        .setup(|app| {
            // Load .env from the current dir or any parent (repo root works from apps/desktop/).
            // Real environment variables take precedence over the file.
            let _ = dotenvy::dotenv();

            let data_dir = app.path().app_data_dir()?;
            let config_dir = app.path().app_config_dir()?;
            std::fs::create_dir_all(&data_dir)?;

            // DATABASE_URL (dev/CI) overrides the first space's storage.
            let first_space_override = match std::env::var("DATABASE_URL") {
                Ok(url) if !url.trim().is_empty() => Some(db::DbConfig::from_env(&data_dir)?),
                _ => None,
            };
            if let Some(config) = &first_space_override {
                eprintln!("First space uses DATABASE_URL ({})", db::backend_name(&config.url));
            }

            let spaces = Spaces::load(config_dir.join("spaces.json"), data_dir, first_space_override)?;
            eprintln!("{} space(s) in {}", spaces.list().len(), config_dir.join("spaces.json").display());
            let window_events = app.handle().clone();
            spaces.on_sync_status(Arc::new(move |status| {
                let _ = window_events.emit(sync::EVENT, status);
            }));
            app.manage(spaces);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
