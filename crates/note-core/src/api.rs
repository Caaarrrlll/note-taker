//! Response types shared by the desktop commands and the web server, so both
//! send the frontend exactly the same JSON.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::entities::{attachments, blocks, device_tokens, documents, users, workspaces};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserResponse {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub is_local: bool,
}

impl From<users::Model> for UserResponse {
    fn from(m: users::Model) -> Self {
        Self { id: m.id, email: m.email, display_name: m.display_name, is_local: m.is_local }
    }
}

/// An uploaded file; `url` (`notetaker-file:<id>`) is what blocks store.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentResponse {
    pub id: Uuid,
    pub file_name: String,
    pub mime_type: String,
    pub size: i64,
    pub url: String,
}

impl From<attachments::Model> for AttachmentResponse {
    fn from(m: attachments::Model) -> Self {
        let url = format!("{}{}", crate::services::attachment_service::FILE_URL_SCHEME, m.id);
        Self { id: m.id, file_name: m.file_name, mime_type: m.mime_type, size: m.size, url }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceResponse {
    pub id: Uuid,
    pub name: String,
}

impl From<workspaces::Model> for WorkspaceResponse {
    fn from(m: workspaces::Model) -> Self {
        Self { id: m.id, name: m.name }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentResponse {
    pub id: Uuid,
    pub title: String,
    pub workspace_id: Uuid,
    pub parent_id: Option<Uuid>,
    pub is_archived: bool,
    pub sort_order: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<documents::Model> for DocumentResponse {
    fn from(m: documents::Model) -> Self {
        Self {
            id: m.id,
            title: m.title,
            workspace_id: m.workspace_id,
            parent_id: m.parent_id,
            is_archived: m.is_archived,
            sort_order: m.sort_order,
            created_at: m.created_at,
            updated_at: m.updated_at,
        }
    }
}

/// A page found by search, with a bit of its text around the first match.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResultResponse {
    pub document: DocumentResponse,
    pub snippet: String,
}

impl From<crate::services::search_service::SearchHit> for SearchResultResponse {
    fn from(hit: crate::services::search_service::SearchHit) -> Self {
        Self { document: hit.document.into(), snippet: hit.snippet }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockResponse {
    pub id: Uuid,
    pub block_type: String,
    pub content: serde_json::Value,
}

impl From<blocks::Model> for BlockResponse {
    fn from(m: blocks::Model) -> Self {
        Self { id: m.id, block_type: m.block_type, content: m.content }
    }
}

/// A signed-in desktop app (the token itself is never sent back).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceResponse {
    pub id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: DateTime<Utc>,
}

impl From<device_tokens::Model> for DeviceResponse {
    fn from(m: device_tokens::Model) -> Self {
        Self { id: m.id, name: m.name, created_at: m.created_at, last_used_at: m.last_used_at }
    }
}
