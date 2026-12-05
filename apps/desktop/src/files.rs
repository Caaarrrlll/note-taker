//! Images and files in pages (ROADMAP Phase 9).
//!
//! - `upload_attachment`: the editor sends a file's raw bytes (not a JSON
//!   number array), with the details in headers.
//! - The `notetaker-file` protocol serves a file to the window, so an image
//!   block's `notetaker-file:<id>` can be shown: the frontend turns it into
//!   `convertFileSrc("<space id>/<file id>", "notetaker-file")`.
//!
//! Both work for every kind of space. A remote space stores new files in its
//! copy and queues the upload; server files are kept in the copy the first
//! time they're shown (sync.rs).
//!
//! `save_export` saves a Markdown export (a zip) where the user picks.

use percent_encoding::percent_decode_str;
use sea_orm::TransactionTrait;
use tauri::http::{header, Response, StatusCode};
use tauri::ipc::{InvokeBody, Request};
use tauri::{AppHandle, Manager, Runtime, State};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

use note_core::api::AttachmentResponse;
use note_core::error::{AppError, AppResult};
use note_core::services::attachment_service;

use crate::spaces::Spaces;
use crate::sync;

pub const PROTOCOL: &str = "notetaker-file";

/// A percent-encoded request header (`encodeURIComponent` on the frontend).
fn header_text(request: &Request<'_>, name: &str) -> AppResult<String> {
    let raw = request
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::Invalid(format!("Missing {name}")))?;
    percent_decode_str(raw)
        .decode_utf8()
        .map(|text| text.into_owned())
        .map_err(|_| AppError::Invalid(format!("Invalid {name}")))
}

/// Save an export (body: the zip's bytes) where the user picks in a Save
/// dialog; header `file-name` (percent-encoded) is the suggested name. The
/// path always comes from the dialog, never from the page. Returns false when
/// the dialog is cancelled.
#[tauri::command]
pub async fn save_export(app: AppHandle, request: Request<'_>) -> AppResult<bool> {
    let file_name = header_text(&request, "file-name")?;
    let InvokeBody::Raw(data) = request.body() else {
        return Err(AppError::Invalid("Expected the file's bytes".into()));
    };
    let data = data.clone();

    let dialog = app.dialog().file().set_file_name(&file_name).add_filter("Zip archive", &["zip"]);
    let picked = tauri::async_runtime::spawn_blocking(move || dialog.blocking_save_file())
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let Some(picked) = picked else {
        return Ok(false);
    };
    let path = picked.into_path().map_err(|e| AppError::Internal(e.to_string()))?;
    std::fs::write(&path, data).map_err(|e| AppError::Internal(format!("Couldn't save {}: {e}", path.display())))?;
    Ok(true)
}

/// Store a file in the space's workspace. Body: the file's bytes. Headers
/// (percent-encoded): `space-id`, `workspace-id`, `file-name`, `mime-type`.
#[tauri::command]
pub async fn upload_attachment(spaces: State<'_, Spaces>, request: Request<'_>) -> AppResult<AttachmentResponse> {
    let space_id = header_text(&request, "space-id")?;
    let workspace_id = Uuid::parse_str(&header_text(&request, "workspace-id")?)
        .map_err(|_| AppError::Invalid("Invalid workspace-id".into()))?;
    let file_name = header_text(&request, "file-name")?;
    let mime_type = header_text(&request, "mime-type")?;
    let InvokeBody::Raw(data) = request.body() else {
        return Err(AppError::Invalid("Expected the file's bytes".into()));
    };
    let data = data.clone();

    let space = spaces.open(&space_id).await?;
    let _lock = space.write_lock().await;
    let txn = space.db.begin().await?;
    let file =
        attachment_service::create_attachment(&txn, space.user_id, workspace_id, &file_name, &mime_type, data).await?;
    space.queue(&txn, None, "upload_attachment", serde_json::json!({ "id": file.id })).await?;
    txn.commit().await?;
    space.changed();
    Ok(file.into())
}

/// Answer a `notetaker-file` request; the path is `/<space id>/<file id>`
/// (possibly percent-encoded as a whole).
pub async fn serve<R: Runtime>(app: &AppHandle<R>, path: &str) -> Response<Vec<u8>> {
    match load(app, path).await {
        Ok((mime_type, disposition, data)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime_type)
            .header(header::CONTENT_DISPOSITION, disposition)
            .header(header::CACHE_CONTROL, "private, max-age=31536000, immutable")
            .header("x-content-type-options", "nosniff")
            .header("content-security-policy", "sandbox; default-src 'none'")
            .body(data),
        Err(e) => Response::builder()
            .status(match e {
                AppError::NotFound(_) => StatusCode::NOT_FOUND,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            })
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(e.to_string().into_bytes()),
    }
    .expect("valid response")
}

async fn load<R: Runtime>(app: &AppHandle<R>, path: &str) -> AppResult<(String, String, Vec<u8>)> {
    let path = percent_decode_str(path).decode_utf8_lossy();
    let (space_id, file_id) = path
        .trim_start_matches('/')
        .split_once('/')
        .ok_or(AppError::NotFound("File"))?;
    let file_id = Uuid::parse_str(file_id).map_err(|_| AppError::NotFound("File"))?;

    let spaces = app.state::<Spaces>();
    let space = spaces.open(space_id).await?;
    let file = match (attachment_service::get_attachment(&space.db, space.user_id, file_id).await, &space.sync) {
        (Err(AppError::NotFound(_)), Some(handle)) => sync::fetch_file(handle, &space.db, space.user_id, file_id).await?,
        (result, _) => result?,
    };
    let disposition = attachment_service::content_disposition(&file.mime_type, &file.file_name);
    Ok((file.mime_type, disposition, file.data))
}
