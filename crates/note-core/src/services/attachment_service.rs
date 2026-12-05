//! Attachments: images and files used in pages. Stored in the database with
//! the notes; blocks refer to them as `notetaker-file:<id>`.

use std::collections::HashSet;

use chrono::{Duration, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, JoinType, QueryFilter, QuerySelect, RelationTrait, Set,
};
use uuid::Uuid;

use crate::entities::{attachments, blocks, documents};
use crate::error::{AppError, AppResult};
use crate::services::workspace_service::get_owned_workspace;

/// Largest file accepted. MariaDB refuses packets over 16 MB by default.
pub const MAX_ATTACHMENT_BYTES: usize = 15 * 1024 * 1024;

/// How blocks refer to an attachment: `notetaker-file:<id>`.
pub const FILE_URL_SCHEME: &str = "notetaker-file:";

/// Unused attachments younger than this are kept: the block that uses a fresh
/// upload is saved a moment after the upload itself.
const SWEEP_GRACE: Duration = Duration::hours(1);

/// Store a file in a workspace.
pub async fn create_attachment<C: ConnectionTrait>(
    db: &C,
    user_id: Uuid,
    workspace_id: Uuid,
    file_name: &str,
    mime_type: &str,
    data: Vec<u8>,
) -> AppResult<attachments::Model> {
    create_attachment_with_id(db, user_id, workspace_id, None, file_name, mime_type, data).await
}

/// Like `create_attachment`, with the ID chosen by the client (offline sync, and
/// the device's copy of a server file). Storing the same file again returns it.
pub async fn create_attachment_with_id<C: ConnectionTrait>(
    db: &C,
    user_id: Uuid,
    workspace_id: Uuid,
    id: Option<Uuid>,
    file_name: &str,
    mime_type: &str,
    data: Vec<u8>,
) -> AppResult<attachments::Model> {
    get_owned_workspace(db, user_id, workspace_id).await?;
    if let Some(id) = id {
        if let Some(existing) = attachments::Entity::find_by_id(id).one(db).await? {
            if existing.workspace_id == workspace_id {
                return Ok(existing);
            }
            return Err(AppError::Invalid("That file ID is already used".into()));
        }
    }
    if data.len() > MAX_ATTACHMENT_BYTES {
        return Err(AppError::Invalid(format!(
            "Files can be at most {} MB",
            MAX_ATTACHMENT_BYTES / 1024 / 1024
        )));
    }
    let attachment = attachments::ActiveModel {
        id: Set(id.unwrap_or_else(Uuid::new_v4)),
        workspace_id: Set(workspace_id),
        file_name: Set(clean_file_name(file_name)),
        mime_type: Set(clean_mime_type(mime_type)),
        size: Set(data.len() as i64),
        data: Set(data),
        ..Default::default()
    };
    Ok(attachment.insert(db).await?)
}

/// A file with its contents, if it is in one of the user's workspaces.
pub async fn get_attachment<C: ConnectionTrait>(db: &C, user_id: Uuid, id: Uuid) -> AppResult<attachments::Model> {
    let attachment = attachments::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or(AppError::NotFound("File"))?;
    match get_owned_workspace(db, user_id, attachment.workspace_id).await {
        Ok(_) => Ok(attachment),
        Err(AppError::NotFound(_)) => Err(AppError::NotFound("File")),
        Err(e) => Err(e),
    }
}

/// Delete the workspace's files that no page uses any more (pages in the trash
/// count as using them, so restoring a page brings its images back).
/// Returns how many were deleted.
pub async fn delete_unused_attachments<C: ConnectionTrait>(db: &C, user_id: Uuid, workspace_id: Uuid) -> AppResult<u64> {
    get_owned_workspace(db, user_id, workspace_id).await?;

    let candidates: Vec<Uuid> = attachments::Entity::find()
        .select_only()
        .column(attachments::Column::Id)
        .filter(attachments::Column::WorkspaceId.eq(workspace_id))
        .filter(attachments::Column::CreatedAt.lt(Utc::now() - SWEEP_GRACE))
        .into_tuple()
        .all(db)
        .await?;
    if candidates.is_empty() {
        return Ok(0);
    }

    let contents: Vec<sea_orm::JsonValue> = blocks::Entity::find()
        .select_only()
        .column(blocks::Column::Content)
        .join(JoinType::InnerJoin, blocks::Relation::Document.def())
        .filter(documents::Column::WorkspaceId.eq(workspace_id))
        .into_tuple()
        .all(db)
        .await?;
    let mut used = HashSet::new();
    for content in &contents {
        used.extend(referenced_ids(&content.to_string()));
    }

    let unused: Vec<Uuid> = candidates.into_iter().filter(|id| !used.contains(id)).collect();
    let mut deleted = 0;
    for chunk in unused.chunks(500) {
        deleted += attachments::Entity::delete_many()
            .filter(attachments::Column::Id.is_in(chunk.to_vec()))
            .exec(db)
            .await?
            .rows_affected;
    }
    Ok(deleted)
}

/// Attachment IDs referred to (`notetaker-file:<id>`) anywhere in `text`.
pub fn referenced_ids(text: &str) -> Vec<Uuid> {
    text.match_indices(FILE_URL_SCHEME)
        .filter_map(|(at, _)| {
            let start = at + FILE_URL_SCHEME.len();
            text.get(start..start + 36).and_then(|id| Uuid::parse_str(id).ok())
        })
        .collect()
}

/// Just the file name (no folders), at most 255 characters.
fn clean_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let base: String = base.chars().filter(|c| !c.is_control()).take(255).collect();
    if base.is_empty() {
        "file".into()
    } else {
        base
    }
}

/// A plain `type/subtype` MIME type, else `application/octet-stream`.
fn clean_mime_type(mime: &str) -> String {
    let mime = mime.trim().to_ascii_lowercase();
    let valid = mime.len() <= 255
        && mime.split_once('/').is_some_and(|(t, s)| {
            let ok = |part: &str| {
                !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || "!#$&-^_.+".contains(c))
            };
            ok(t) && ok(s)
        });
    if valid {
        mime
    } else {
        "application/octet-stream".into()
    }
}

/// Types shown inline (in an `<img>`, `<video>` or `<audio>`). Anything else,
/// SVG and HTML included (they can run scripts), is only offered as a download.
pub fn shows_inline(mime_type: &str) -> bool {
    const IMAGES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp", "image/avif", "image/bmp"];
    IMAGES.contains(&mime_type) || mime_type.starts_with("video/") || mime_type.starts_with("audio/")
}

/// The `Content-Disposition` header for serving a file.
pub fn content_disposition(mime_type: &str, file_name: &str) -> String {
    let kind = if shows_inline(mime_type) { "inline" } else { "attachment" };
    format!("{kind}; filename*=UTF-8''{}", percent_encode(file_name))
}

/// The file name in a `Content-Disposition` made by `content_disposition`.
pub fn file_name_from_disposition(disposition: &str) -> Option<String> {
    let encoded = disposition.split("filename*=UTF-8''").nth(1)?;
    let bytes = encoded.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok().filter(|name| !name.is_empty())
}

/// Percent-encode everything except RFC 3986 unreserved characters (for
/// `filename*=` and query strings).
pub fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
