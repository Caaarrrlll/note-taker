use sea_orm::TransactionTrait;
use serde_json::json;
use tauri::State;
use uuid::Uuid;

use note_core::api::{DocumentResponse, SearchResultResponse};
use note_core::error::AppResult;
use note_core::services::{document_service, search_service};
use crate::spaces::Spaces;

// Every space reads and writes its own database; a remote space's is the
// device's copy, and its changes are also queued for the server (sync.rs).

#[tauri::command]
pub async fn list_documents(
    spaces: State<'_, Spaces>,
    space_id: String,
    workspace_id: Uuid,
) -> AppResult<Vec<DocumentResponse>> {
    let space = spaces.open(&space_id).await?;
    let docs = document_service::list_documents(&space.db, space.user_id, workspace_id).await?;
    Ok(docs.into_iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn get_document(
    spaces: State<'_, Spaces>,
    space_id: String,
    id: Uuid,
) -> AppResult<DocumentResponse> {
    let space = spaces.open(&space_id).await?;
    Ok(document_service::get_owned_document(&space.db, space.user_id, id).await?.into())
}

#[tauri::command]
pub async fn create_document(
    spaces: State<'_, Spaces>,
    space_id: String,
    workspace_id: Uuid,
    title: String,
    parent_id: Option<Uuid>,
) -> AppResult<DocumentResponse> {
    let space = spaces.open(&space_id).await?;
    let _lock = space.write_lock().await;
    let txn = space.db.begin().await?;
    let doc = document_service::create_document(&txn, space.user_id, workspace_id, &title, parent_id).await?;
    let args = json!({ "workspaceId": workspace_id, "title": doc.title, "parentId": parent_id, "id": doc.id });
    space.queue(&txn, Some(doc.id), "create_document", args).await?;
    txn.commit().await?;
    space.changed();
    Ok(doc.into())
}

#[tauri::command]
pub async fn update_document_title(
    spaces: State<'_, Spaces>,
    space_id: String,
    id: Uuid,
    title: String,
) -> AppResult<DocumentResponse> {
    let space = spaces.open(&space_id).await?;
    let _lock = space.write_lock().await;
    let txn = space.db.begin().await?;
    let doc = document_service::update_document_title(&txn, space.user_id, id, &title).await?;
    space.queue(&txn, Some(id), "update_document_title", json!({ "id": id, "title": doc.title })).await?;
    txn.commit().await?;
    space.changed();
    Ok(doc.into())
}

/// Archives the page and everything nested under it; returns the archived IDs.
#[tauri::command]
pub async fn archive_document(
    spaces: State<'_, Spaces>,
    space_id: String,
    id: Uuid,
) -> AppResult<Vec<Uuid>> {
    let space = spaces.open(&space_id).await?;
    let _lock = space.write_lock().await;
    let txn = space.db.begin().await?;
    let ids = document_service::archive_document(&txn, space.user_id, id).await?;
    space.queue(&txn, Some(id), "archive_document", json!({ "id": id })).await?;
    txn.commit().await?;
    space.changed();
    Ok(ids)
}

#[tauri::command]
pub async fn move_document(
    spaces: State<'_, Spaces>,
    space_id: String,
    id: Uuid,
    parent_id: Option<Uuid>,
    position: Option<usize>,
) -> AppResult<DocumentResponse> {
    let space = spaces.open(&space_id).await?;
    let _lock = space.write_lock().await;
    let txn = space.db.begin().await?;
    let doc = document_service::move_document(&txn, space.user_id, id, parent_id, position).await?;
    let args = json!({ "id": id, "parentId": parent_id, "position": position });
    space.queue(&txn, Some(id), "move_document", args).await?;
    txn.commit().await?;
    space.changed();
    Ok(doc.into())
}

/// Pages whose title or text contains every word of `query` (best first).
#[tauri::command]
pub async fn search_documents(
    spaces: State<'_, Spaces>,
    space_id: String,
    workspace_id: Uuid,
    query: String,
) -> AppResult<Vec<SearchResultResponse>> {
    let space = spaces.open(&space_id).await?;
    let hits = search_service::search_documents(&space.db, space.user_id, workspace_id, &query).await?;
    Ok(hits.into_iter().map(Into::into).collect())
}

/// Pages in the trash (archived), most recently deleted first.
#[tauri::command]
pub async fn list_archived_documents(
    spaces: State<'_, Spaces>,
    space_id: String,
    workspace_id: Uuid,
) -> AppResult<Vec<DocumentResponse>> {
    let space = spaces.open(&space_id).await?;
    let docs = document_service::list_archived_documents(&space.db, space.user_id, workspace_id).await?;
    Ok(docs.into_iter().map(Into::into).collect())
}

/// Restores the page and its nested pages; returns the restored pages.
#[tauri::command]
pub async fn restore_document(
    spaces: State<'_, Spaces>,
    space_id: String,
    id: Uuid,
) -> AppResult<Vec<DocumentResponse>> {
    let space = spaces.open(&space_id).await?;
    let _lock = space.write_lock().await;
    let txn = space.db.begin().await?;
    let docs = document_service::restore_document(&txn, space.user_id, id).await?;
    space.queue(&txn, Some(id), "restore_document", json!({ "id": id })).await?;
    txn.commit().await?;
    space.changed();
    Ok(docs.into_iter().map(Into::into).collect())
}

/// Permanently deletes a trashed page and its nested pages; returns the deleted IDs.
#[tauri::command]
pub async fn delete_document_permanently(
    spaces: State<'_, Spaces>,
    space_id: String,
    id: Uuid,
) -> AppResult<Vec<Uuid>> {
    let space = spaces.open(&space_id).await?;
    let _lock = space.write_lock().await;
    let txn = space.db.begin().await?;
    let ids = document_service::delete_document_permanently(&txn, space.user_id, id).await?;
    space.queue(&txn, Some(id), "delete_document_permanently", json!({ "id": id })).await?;
    txn.commit().await?;
    space.changed();
    Ok(ids)
}
