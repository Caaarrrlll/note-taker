use serde_json::json;
use tauri::State;
use uuid::Uuid;

use note_core::api::{DocumentResponse, SearchResultResponse};
use note_core::error::AppResult;
use note_core::services::{document_service, search_service};
use crate::spaces::Spaces;


#[tauri::command]
pub async fn list_documents(
    spaces: State<'_, Spaces>,
    space_id: String,
    workspace_id: Uuid,
) -> AppResult<Vec<DocumentResponse>> {
    if let Some(remote) = spaces.remote(&space_id)? {
        return remote.client.call("list_documents", json!({ "workspaceId": workspace_id })).await;
    }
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
    if let Some(remote) = spaces.remote(&space_id)? {
        return remote.client.call("get_document", json!({ "id": id })).await;
    }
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
    if let Some(remote) = spaces.remote(&space_id)? {
        return remote.client.call("create_document", json!({ "workspaceId": workspace_id, "title": title, "parentId": parent_id })).await;
    }
    let space = spaces.open(&space_id).await?;
    Ok(document_service::create_document(&space.db, space.user_id, workspace_id, &title, parent_id).await?.into())
}

#[tauri::command]
pub async fn update_document_title(
    spaces: State<'_, Spaces>,
    space_id: String,
    id: Uuid,
    title: String,
) -> AppResult<DocumentResponse> {
    if let Some(remote) = spaces.remote(&space_id)? {
        return remote.client.call("update_document_title", json!({ "id": id, "title": title })).await;
    }
    let space = spaces.open(&space_id).await?;
    Ok(document_service::update_document_title(&space.db, space.user_id, id, &title).await?.into())
}

/// Archives the page and everything nested under it; returns the archived IDs.
#[tauri::command]
pub async fn archive_document(
    spaces: State<'_, Spaces>,
    space_id: String,
    id: Uuid,
) -> AppResult<Vec<Uuid>> {
    if let Some(remote) = spaces.remote(&space_id)? {
        return remote.client.call("archive_document", json!({ "id": id })).await;
    }
    let space = spaces.open(&space_id).await?;
    document_service::archive_document(&space.db, space.user_id, id).await
}

#[tauri::command]
pub async fn move_document(
    spaces: State<'_, Spaces>,
    space_id: String,
    id: Uuid,
    parent_id: Option<Uuid>,
    position: Option<usize>,
) -> AppResult<DocumentResponse> {
    if let Some(remote) = spaces.remote(&space_id)? {
        let args = json!({ "id": id, "parentId": parent_id, "position": position });
        return remote.client.call("move_document", args).await;
    }
    let space = spaces.open(&space_id).await?;
    Ok(document_service::move_document(&space.db, space.user_id, id, parent_id, position).await?.into())
}

/// Pages whose title or text contains every word of `query` (best first).
#[tauri::command]
pub async fn search_documents(
    spaces: State<'_, Spaces>,
    space_id: String,
    workspace_id: Uuid,
    query: String,
) -> AppResult<Vec<SearchResultResponse>> {
    if let Some(remote) = spaces.remote(&space_id)? {
        return remote
            .client
            .call("search_documents", json!({ "workspaceId": workspace_id, "query": query }))
            .await;
    }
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
    if let Some(remote) = spaces.remote(&space_id)? {
        return remote.client.call("list_archived_documents", json!({ "workspaceId": workspace_id })).await;
    }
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
    if let Some(remote) = spaces.remote(&space_id)? {
        return remote.client.call("restore_document", json!({ "id": id })).await;
    }
    let space = spaces.open(&space_id).await?;
    let docs = document_service::restore_document(&space.db, space.user_id, id).await?;
    Ok(docs.into_iter().map(Into::into).collect())
}

/// Permanently deletes a trashed page and its nested pages; returns the deleted IDs.
#[tauri::command]
pub async fn delete_document_permanently(
    spaces: State<'_, Spaces>,
    space_id: String,
    id: Uuid,
) -> AppResult<Vec<Uuid>> {
    if let Some(remote) = spaces.remote(&space_id)? {
        return remote.client.call("delete_document_permanently", json!({ "id": id })).await;
    }
    let space = spaces.open(&space_id).await?;
    document_service::delete_document_permanently(&space.db, space.user_id, id).await
}
