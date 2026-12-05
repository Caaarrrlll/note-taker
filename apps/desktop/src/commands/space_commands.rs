use std::path::PathBuf;

use tauri::State;

use note_core::db::server::ServerSettings;
use note_core::error::AppResult;
use crate::spaces::{ServerCheck, Space, Spaces};
use crate::sync::SyncStatus;

/// A remote space's sync state (`null` for other spaces). Changes also arrive
/// as `sync-status` events.
#[tauri::command]
pub async fn get_sync_status(spaces: State<'_, Spaces>, space_id: String) -> AppResult<Option<SyncStatus>> {
    Ok(spaces.sync_status(&space_id).await)
}

/// Sync a remote space now (the "Sync now" button).
#[tauri::command]
pub async fn sync_now(spaces: State<'_, Spaces>, space_id: String) -> AppResult<()> {
    spaces.open(&space_id).await?.changed();
    Ok(())
}

#[tauri::command]
pub fn list_spaces(spaces: State<'_, Spaces>) -> Vec<Space> {
    spaces.list()
}

/// `path`: an existing notes file to open, or a new file to create. Omit it to
/// put the file in the app data folder.
#[tauri::command]
pub async fn create_space(
    spaces: State<'_, Spaces>,
    name: String,
    color: String,
    path: Option<String>,
) -> AppResult<Space> {
    spaces.create(&name, &color, path.map(PathBuf::from)).await
}

#[tauri::command]
pub async fn update_space(spaces: State<'_, Spaces>, id: String, name: String, color: String) -> AppResult<Space> {
    spaces.update(&id, &name, &color).await
}

/// Removes the space from the list; its file stays on disk.
#[tauri::command]
pub async fn remove_space(spaces: State<'_, Spaces>, id: String) -> AppResult<()> {
    spaces.remove(&id).await
}

/// Copies the space's file to `path`, verifies it, and switches to it. The old file is kept.
#[tauri::command]
pub async fn move_space_file(spaces: State<'_, Spaces>, id: String, path: String) -> AppResult<Space> {
    spaces.move_file(&id, PathBuf::from(path)).await
}

/// "Test connection": is the server reachable with these settings, and does
/// the database exist? An empty `password` with `spaceId` uses that space's
/// saved password.
#[tauri::command]
pub async fn test_server_connection(
    spaces: State<'_, Spaces>,
    settings: ServerSettings,
    password: String,
    space_id: Option<String>,
) -> AppResult<ServerCheck> {
    spaces.test_server(&settings, &password, space_id.as_deref()).await
}

/// A space stored in a PostgreSQL/MariaDB database. With `createDatabase`,
/// the database is created on the server if it's missing.
#[tauri::command]
pub async fn create_server_space(
    spaces: State<'_, Spaces>,
    name: String,
    color: String,
    settings: ServerSettings,
    password: String,
    create_database: bool,
) -> AppResult<Space> {
    spaces.create_server(&name, &color, settings, &password, create_database).await
}

/// Change a server space's connection settings; `password: null` keeps the saved one.
#[tauri::command]
pub async fn update_server_space(
    spaces: State<'_, Spaces>,
    id: String,
    settings: ServerSettings,
    password: Option<String>,
) -> AppResult<Space> {
    spaces.update_server(&id, settings, password.as_deref()).await
}

/// Copy a file space into a database on a server (created if missing and
/// `createDatabase`), check the copy, and switch to it. The file is kept.
#[tauri::command]
pub async fn move_space_to_server(
    spaces: State<'_, Spaces>,
    id: String,
    settings: ServerSettings,
    password: String,
    create_database: bool,
) -> AppResult<Space> {
    spaces.move_to_server(&id, settings, &password, create_database).await
}

/// Copy a server space into a new local SQLite file, check it, and switch to
/// it. The server database is kept.
#[tauri::command]
pub async fn move_space_to_file(spaces: State<'_, Spaces>, id: String, path: String) -> AppResult<Space> {
    spaces.move_to_file(&id, PathBuf::from(path)).await
}

/// "Test connection" for a Note Taker server address.
#[tauri::command]
pub async fn test_remote_server(url: String) -> AppResult<()> {
    crate::remote::check_server(&url).await
}

/// A space on a Note Taker server: signs this device in and links the server
/// workspace named like the space (created if missing).
#[tauri::command]
pub async fn create_remote_space(
    spaces: State<'_, Spaces>,
    name: String,
    color: String,
    url: String,
    email: String,
    password: String,
) -> AppResult<Space> {
    spaces.create_remote(&name, &color, &url, &email, &password).await
}

/// Sign a remote space in again (new device token; the old one is revoked).
#[tauri::command]
pub async fn update_remote_space(
    spaces: State<'_, Spaces>,
    id: String,
    url: String,
    email: String,
    password: String,
) -> AppResult<Space> {
    spaces.update_remote(&id, &url, &email, &password).await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedToRemote {
    pub space: Space,
    pub copied: crate::remote::CopyReport,
}

/// Copy a local-file or database-server space into a workspace on a Note Taker
/// server, check it, and switch the space to it. The old storage is kept.
#[tauri::command]
pub async fn move_space_to_remote(
    spaces: State<'_, Spaces>,
    id: String,
    url: String,
    email: String,
    password: String,
) -> AppResult<MovedToRemote> {
    let (space, copied) = spaces.move_to_remote(&id, &url, &email, &password).await?;
    Ok(MovedToRemote { space, copied })
}
