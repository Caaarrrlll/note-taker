use serde_json::json;
use tauri::State;

use note_core::api::WorkspaceResponse;
use note_core::error::AppResult;
use note_core::services::workspace_service;
use crate::spaces::Spaces;

/// The space's workspace. A remote space shows only the server workspace it's linked to.
#[tauri::command]
pub async fn list_workspaces(
    spaces: State<'_, Spaces>,
    space_id: String,
) -> AppResult<Vec<WorkspaceResponse>> {
    if let Some(remote) = spaces.remote(&space_id)? {
        let all: Vec<WorkspaceResponse> = remote.client.call("list_workspaces", json!({})).await?;
        return Ok(all.into_iter().filter(|w| w.id == remote.workspace_id).collect());
    }
    let space = spaces.open(&space_id).await?;
    let list = workspace_service::list_user_workspaces(&space.db, space.user_id).await?;
    Ok(list.into_iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn create_workspace(
    spaces: State<'_, Spaces>,
    space_id: String,
    name: String,
) -> AppResult<WorkspaceResponse> {
    if let Some(remote) = spaces.remote(&space_id)? {
        return remote.client.call("create_workspace", json!({ "name": name })).await;
    }
    let space = spaces.open(&space_id).await?;
    Ok(workspace_service::create_workspace(&space.db, space.user_id, &name).await?.into())
}
