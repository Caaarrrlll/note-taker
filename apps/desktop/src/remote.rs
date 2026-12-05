//! Remote spaces (ROADMAP D8): talk to a self-hosted note-server over HTTPS.
//!
//! The desktop signs in once (`/api/auth/device`) and keeps the returned device
//! token in the OS keychain. Every note command for a remote space is then sent
//! as `POST <server>/api/<command>` with the same JSON arguments the desktop
//! commands take, plus `Authorization: Bearer <token>`. The server runs the
//! same services, so responses have exactly the shape the frontend expects.

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use note_core::api::AttachmentResponse;
use note_core::error::{AppError, AppResult};
use note_core::services::attachment_service;

const CSRF_HEADER: &str = "X-Requested-With";
const CSRF_VALUE: &str = "note-taker";

/// `https://host[:port]` without a trailing slash. Plain `http://` is only
/// accepted for localhost (development and tests): tokens must not travel unencrypted.
pub fn normalize_url(url: &str) -> AppResult<String> {
    let url = url.trim().trim_end_matches('/');
    let parsed = url::Url::parse(url).map_err(|_| AppError::Invalid("Enter the server address, e.g. https://notes.example.org".into()))?;
    let local = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    match parsed.scheme() {
        "https" => {}
        "http" if local => {}
        "http" => return Err(AppError::Invalid("Use https:// — sign-in tokens must not be sent unencrypted".into())),
        _ => return Err(AppError::Invalid("Enter the server address, e.g. https://notes.example.org".into())),
    }
    if parsed.host_str().is_none() || parsed.path() != "/" && !parsed.path().is_empty() {
        return Err(AppError::Invalid("Enter only the server address, without a path".into()));
    }
    Ok(url.to_string())
}

fn http() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| AppError::Internal(format!("HTTP client: {e}")))
}

fn unreachable(base: &str, e: reqwest::Error) -> AppError {
    AppError::Unreachable(format!("Can't reach {base}: {e}"))
}

#[derive(Deserialize)]
struct ErrorBody {
    kind: String,
    message: String,
}

/// Turn a non-2xx answer into the same error the local services would give.
async fn server_error(response: reqwest::Response) -> AppError {
    let status = response.status();
    match response.json::<ErrorBody>().await {
        Ok(body) if body.kind == "unauthenticated" => AppError::Unauthenticated,
        Ok(body) if body.kind == "invalidCredentials" => AppError::InvalidCredentials,
        Ok(body) if body.kind == "conflict" => AppError::Conflict(body.message),
        Ok(body) if body.kind == "notFound" => AppError::NotFound("Item"),
        // The server failed (not the request): worth trying again later.
        Ok(body) if status.is_server_error() => AppError::Internal(body.message),
        Ok(body) => AppError::Invalid(body.message),
        Err(_) => AppError::Invalid(format!("The server answered {status}. Is this a Note Taker server?")),
    }
}

/// "Test connection": does a Note Taker server answer at `url`?
pub async fn check_server(url: &str) -> AppResult<()> {
    let base = normalize_url(url)?;
    let response = http()?
        .get(format!("{base}/api/auth/status"))
        .send()
        .await
        .map_err(|e| unreachable(&base, e))?;
    if !response.status().is_success() {
        return Err(AppError::Invalid(format!(
            "{base} answered {}. Is this a Note Taker server?",
            response.status()
        )));
    }
    response
        .json::<Value>()
        .await
        .ok()
        .filter(|v| v.get("needsSetup").is_some())
        .map(|_| ())
        .ok_or_else(|| AppError::Invalid(format!("{base} doesn't look like a Note Taker server")))
}

/// Sign this device in; returns the device token to keep in the keychain.
pub async fn sign_in(url: &str, email: &str, password: &str, device_name: &str) -> AppResult<String> {
    let base = normalize_url(url)?;
    let response = http()?
        .post(format!("{base}/api/auth/device"))
        .header(CSRF_HEADER, CSRF_VALUE)
        .json(&json!({ "email": email, "password": password, "deviceName": device_name }))
        .send()
        .await
        .map_err(|e| unreachable(&base, e))?;
    if !response.status().is_success() {
        return Err(server_error(response).await);
    }
    #[derive(Deserialize)]
    struct SignedIn {
        token: String,
    }
    let signed_in: SignedIn = response
        .json()
        .await
        .map_err(|e| AppError::Invalid(format!("Unexpected answer from {base}: {e}")))?;
    Ok(signed_in.token)
}

/// Best effort: revoke this device's token on the server.
pub async fn sign_out(url: &str, token: &str) {
    if let (Ok(base), Ok(client)) = (normalize_url(url), http()) {
        let _ = client
            .post(format!("{base}/api/auth/device/sign-out"))
            .header(CSRF_HEADER, CSRF_VALUE)
            .bearer_auth(token)
            .send()
            .await;
    }
}

/// A signed-in connection to one server.
#[derive(Clone)]
pub struct RemoteClient {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl RemoteClient {
    pub fn new(url: &str, token: String) -> AppResult<Self> {
        Ok(Self { base: normalize_url(url)?, token, http: http()? })
    }

    /// Run a note command on the server and decode its answer.
    pub async fn call<T: DeserializeOwned>(&self, command: &str, args: Value) -> AppResult<T> {
        let response = self
            .http
            .post(format!("{}/api/{command}", self.base))
            .header(CSRF_HEADER, CSRF_VALUE)
            .bearer_auth(&self.token)
            .json(&args)
            .send()
            .await
            .map_err(|e| unreachable(&self.base, e))?;
        if !response.status().is_success() {
            return Err(server_error(response).await);
        }
        response
            .json::<T>()
            .await
            .map_err(|e| AppError::Invalid(format!("Unexpected answer from {}: {e}", self.base)))
    }
}

impl RemoteClient {
    /// Upload a file into a server workspace (`POST /api/files`).
    pub async fn upload(
        &self,
        workspace_id: uuid::Uuid,
        file_name: &str,
        mime_type: &str,
        data: Vec<u8>,
    ) -> AppResult<AttachmentResponse> {
        self.upload_with_id(workspace_id, None, file_name, mime_type, data).await
    }

    /// `upload` with the file's ID chosen here (files added offline).
    pub async fn upload_with_id(
        &self,
        workspace_id: uuid::Uuid,
        id: Option<uuid::Uuid>,
        file_name: &str,
        mime_type: &str,
        data: Vec<u8>,
    ) -> AppResult<AttachmentResponse> {
        let mut url = format!(
            "{}/api/files?workspaceId={workspace_id}&name={}",
            self.base,
            attachment_service::percent_encode(file_name)
        );
        if let Some(id) = id {
            url.push_str(&format!("&id={id}"));
        }
        let response = self
            .http
            .post(url)
            .header(CSRF_HEADER, CSRF_VALUE)
            .header(reqwest::header::CONTENT_TYPE, mime_type)
            .bearer_auth(&self.token)
            .body(data)
            .send()
            .await
            .map_err(|e| unreachable(&self.base, e))?;
        if !response.status().is_success() {
            return Err(server_error(response).await);
        }
        response
            .json()
            .await
            .map_err(|e| AppError::Invalid(format!("Unexpected answer from {}: {e}", self.base)))
    }

    /// Download a file (`GET /api/files/<id>`): its type, `Content-Disposition` and bytes.
    pub async fn download(&self, id: uuid::Uuid) -> AppResult<(String, String, Vec<u8>)> {
        let response = self
            .http
            .get(format!("{}/api/files/{id}", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|e| unreachable(&self.base, e))?;
        if !response.status().is_success() {
            return Err(server_error(response).await);
        }
        let header = |name: reqwest::header::HeaderName| {
            response.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string()
        };
        let mime_type = header(reqwest::header::CONTENT_TYPE);
        let disposition = header(reqwest::header::CONTENT_DISPOSITION);
        let data = response.bytes().await.map_err(|e| unreachable(&self.base, e))?.to_vec();
        Ok((mime_type, disposition, data))
    }
}

/// What `copy_to_remote` copied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyReport {
    pub pages: usize,
    pub blocks: usize,
    pub files: usize,
}

/// Point page links (`pageLink` blocks, including nested ones) at the new page ids.
fn remap_page_links(value: &mut Value, ids: &std::collections::HashMap<String, String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(page_id)) = map.get_mut("pageId") {
                if let Some(new_id) = ids.get(page_id.as_str()) {
                    *page_id = new_id.clone();
                }
            }
            for v in map.values_mut() {
                remap_page_links(v, ids);
            }
        }
        Value::Array(items) => {
            for v in items {
                remap_page_links(v, ids);
            }
        }
        _ => {}
    }
}

/// Point file links (`notetaker-file:<id>`, in any string) at the uploaded copies.
fn remap_file_links(value: &mut Value, ids: &std::collections::HashMap<uuid::Uuid, uuid::Uuid>) {
    match value {
        Value::String(text) if text.contains(attachment_service::FILE_URL_SCHEME) => {
            for old in attachment_service::referenced_ids(text) {
                if let Some(new) = ids.get(&old) {
                    let scheme = attachment_service::FILE_URL_SCHEME;
                    *text = text.replace(&format!("{scheme}{old}"), &format!("{scheme}{new}"));
                }
            }
        }
        Value::Object(map) => map.values_mut().for_each(|v| remap_file_links(v, ids)),
        Value::Array(items) => items.iter_mut().for_each(|v| remap_file_links(v, ids)),
        _ => {}
    }
}

/// Copy every page (with its blocks, nesting, page links, files and trash state) of
/// the local `user_id`'s workspace in `db` into the empty server workspace
/// `workspace_id`, then check the copy. On failure, pages already created on
/// the server are deleted again. The local data is only read.
pub async fn copy_to_remote<C: sea_orm::ConnectionTrait>(
    db: &C,
    user_id: uuid::Uuid,
    client: &RemoteClient,
    workspace_id: uuid::Uuid,
) -> AppResult<CopyReport> {
    use std::collections::{HashMap, HashSet};

    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect};

    use note_core::api::{BlockResponse, DocumentResponse};
    use note_core::entities::attachments;
    use note_core::services::{block_service, document_service, workspace_service};

    // The target must be empty, so a move can't mix two sets of notes.
    let existing: Vec<DocumentResponse> = client.call("list_documents", json!({ "workspaceId": workspace_id })).await?;
    let trashed: Vec<DocumentResponse> =
        client.call("list_archived_documents", json!({ "workspaceId": workspace_id })).await?;
    if !existing.is_empty() || !trashed.is_empty() {
        return Err(AppError::Invalid(
            "The server already has pages in a workspace with this space's name. Rename the space (or that workspace) and try again.".into(),
        ));
    }

    let source_ws = workspace_service::list_user_workspaces(db, user_id)
        .await?
        .into_iter()
        .next()
        .ok_or(AppError::NotFound("Workspace"))?;
    let mut pages = document_service::list_documents(db, user_id, source_ws.id).await?;
    pages.extend(document_service::list_archived_documents(db, user_id, source_ws.id).await?);
    // Display order, so each parent's children are created (and numbered) in the same order.
    pages.sort_by_key(|p| (p.sort_order, p.created_at));

    let mut new_ids: HashMap<String, String> = HashMap::new();
    let result = async {
        // Parents before children: repeat passes until every page is placed.
        let mut remaining = pages.clone();
        while !remaining.is_empty() {
            let before = remaining.len();
            let mut next = Vec::new();
            for page in remaining {
                let parent = match page.parent_id {
                    None => None,
                    Some(p) => match new_ids.get(&p.to_string()) {
                        Some(new) => Some(new.clone()),
                        // Parent not copied yet (or outside this workspace): later pass / top level.
                        None if pages.iter().any(|x| x.id == p) => {
                            next.push(page);
                            continue;
                        }
                        None => None,
                    },
                };
                let created: DocumentResponse = client
                    .call(
                        "create_document",
                        json!({ "workspaceId": workspace_id, "title": page.title, "parentId": parent }),
                    )
                    .await?;
                new_ids.insert(page.id.to_string(), created.id.to_string());
            }
            if next.len() == before {
                return Err(AppError::Internal("Page tree has a cycle; nothing more can be placed".into()));
            }
            remaining = next;
        }

        // Files, one at a time (each can be megabytes).
        let file_ids: Vec<uuid::Uuid> = attachments::Entity::find()
            .select_only()
            .column(attachments::Column::Id)
            .filter(attachments::Column::WorkspaceId.eq(source_ws.id))
            .into_tuple()
            .all(db)
            .await?;
        let mut new_files = HashMap::new();
        for id in &file_ids {
            let file = attachment_service::get_attachment(db, user_id, *id).await?;
            let uploaded = client.upload(workspace_id, &file.file_name, &file.mime_type, file.data).await?;
            new_files.insert(*id, uploaded.id);
        }

        // Content, with page and file links pointing at the new copies.
        let mut blocks_copied = 0;
        for page in &pages {
            let blocks = block_service::get_document_blocks(db, user_id, page.id).await?;
            if blocks.is_empty() {
                continue;
            }
            blocks_copied += blocks.len();
            let input: Vec<block_service::BlockInput> = blocks
                .into_iter()
                .map(|b| {
                    let mut content = b.content;
                    remap_page_links(&mut content, &new_ids);
                    remap_file_links(&mut content, &new_files);
                    block_service::BlockInput { id: Some(b.id.to_string()), block_type: b.block_type, content }
                })
                .collect();
            client
                .call::<serde_json::Value>(
                    "save_document_blocks",
                    json!({ "documentId": new_ids[&page.id.to_string()], "blocks": input }),
                )
                .await?;
        }

        // Trash: archive the top of each trashed subtree (archiving cascades).
        let archived: HashSet<_> = pages.iter().filter(|p| p.is_archived).map(|p| p.id).collect();
        for page in pages.iter().filter(|p| p.is_archived) {
            if page.parent_id.is_some_and(|p| archived.contains(&p)) {
                continue;
            }
            client
                .call::<Vec<String>>("archive_document", json!({ "id": new_ids[&page.id.to_string()] }))
                .await?;
        }

        // Check: same number of pages (live + trash) and blocks on the server.
        let live: Vec<DocumentResponse> = client.call("list_documents", json!({ "workspaceId": workspace_id })).await?;
        let trash: Vec<DocumentResponse> =
            client.call("list_archived_documents", json!({ "workspaceId": workspace_id })).await?;
        let mut blocks_on_server = 0;
        for page in live.iter().chain(trash.iter()) {
            let blocks: Vec<BlockResponse> = client.call("get_document_blocks", json!({ "documentId": page.id })).await?;
            blocks_on_server += blocks.len();
        }
        let report = CopyReport { pages: live.len() + trash.len(), blocks: blocks_on_server, files: new_files.len() };
        let expected = CopyReport { pages: pages.len(), blocks: blocks_copied, files: file_ids.len() };
        if report != expected {
            return Err(AppError::Internal(format!(
                "The copy on the server didn't match (expected {expected:?}, found {report:?})"
            )));
        }
        Ok(report)
    }
    .await;

    if result.is_err() {
        // Best effort: remove what was created, so a retry starts from an empty workspace.
        for (old, new) in &new_ids {
            let is_root = pages
                .iter()
                .find(|p| &p.id.to_string() == old)
                .is_some_and(|p| p.parent_id.is_none_or(|parent| !new_ids.contains_key(&parent.to_string())));
            if is_root {
                let _ = client.call::<Vec<String>>("archive_document", json!({ "id": new })).await;
                let _ = client.call::<Vec<String>>("delete_document_permanently", json!({ "id": new })).await;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_must_be_https_except_on_localhost() {
        assert_eq!(normalize_url(" https://notes.example.org/ ").unwrap(), "https://notes.example.org");
        assert_eq!(normalize_url("http://127.0.0.1:8080").unwrap(), "http://127.0.0.1:8080");
        assert!(normalize_url("http://notes.example.org").is_err(), "no plain HTTP over the network");
        assert!(normalize_url("notes.example.org").is_err());
        assert!(normalize_url("https://notes.example.org/api").is_err(), "no path");
        assert!(normalize_url("ftp://notes.example.org").is_err());
    }
}
