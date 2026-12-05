//! Spaces: separate sets of notes (e.g. Work, Personal, School), each stored in
//! its own local SQLite file or in its own database on a PostgreSQL/MariaDB
//! server (ROADMAP Phase 6).
//!
//! The space list lives in `spaces.json` in the app config dir, because it has
//! to exist before any database is opened. Server passwords never go in that
//! file: they live in the OS keychain (Windows Credential Manager, macOS
//! Keychain, Secret Service). Each space's database keeps its own local user and
//! workspace, created on first open. Connections are opened lazily, one pool per
//! space.
//!
//! A remote space (a workspace on a Note Taker server) is opened as the
//! device's SQLite copy of that workspace, kept in sync in the background
//! (sync.rs).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, EntityTrait, PaginatorTrait, Statement};
use serde::{Deserialize, Serialize};
use tauri::async_runtime::Mutex as AsyncMutex;
use uuid::Uuid;

use note_core::db::server::{self, ServerSettings};
use note_core::db::{self, DbConfig};
use note_core::entities::{blocks, documents, users, workspaces};
use note_core::error::{AppError, AppResult};
use note_core::api::WorkspaceResponse;
use note_core::services::{auth_service, workspace_service};

use crate::remote::{self, RemoteClient};
use crate::sync::{self, SyncHandle};

/// File name of the first space, so installs from before spaces keep their notes.
const LEGACY_DB_FILE: &str = db::DEFAULT_SQLITE_FILE;

/// OS keychain service name for server passwords (one entry per space).
const KEYCHAIN_SERVICE: &str = "com.caaarrrlll.notetaker";

/// Exactly one of `path` and `server` is set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: String,
    pub name: String,
    /// `#rrggbb`
    pub color: String,
    /// Local storage: the space's SQLite file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// Server storage: where the space's database lives (password in the keychain).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerSettings>,
    /// Remote storage: a workspace on a Note Taker server (device token in the keychain).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteSettings>,
}

/// Where a remote space lives on a Note Taker server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSettings {
    /// `https://…` of the note-server.
    pub url: String,
    /// The account signed in on this device.
    pub email: String,
    /// The workspace on the server that holds this space's pages.
    pub workspace_id: Uuid,
}

/// A remote space ready to use: client plus the workspace it's bound to.
#[derive(Clone)]
pub struct RemoteSpace {
    pub client: RemoteClient,
    pub workspace_id: Uuid,
}

/// "Note Taker on <computer name>", shown in the server's device list.
fn device_name() -> String {
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "this computer".into());
    format!("Note Taker on {host}")
}

/// Result of "Test connection".
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerCheck {
    pub database_exists: bool,
}

fn keychain_entry(space_id: &str) -> AppResult<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, &format!("space:{space_id}"))
        .map_err(|e| AppError::Internal(format!("OS keychain unavailable: {e}")))
}

fn save_password(space_id: &str, password: &str) -> AppResult<()> {
    keychain_entry(space_id)?
        .set_password(password)
        .map_err(|e| AppError::Internal(format!("Couldn't save the password in the OS keychain: {e}")))
}

/// The stored password; empty if none was saved.
pub(crate) fn load_password(space_id: &str) -> AppResult<String> {
    match keychain_entry(space_id)?.get_password() {
        Ok(password) => Ok(password),
        Err(keyring::Error::NoEntry) => Ok(String::new()),
        Err(e) => Err(AppError::Internal(format!("Couldn't read the password from the OS keychain: {e}"))),
    }
}

fn delete_password(space_id: &str) {
    if let Ok(entry) = keychain_entry(space_id) {
        let _ = entry.delete_credential();
    }
}

fn same_server(a: &ServerSettings, b: &ServerSettings) -> bool {
    a.engine == b.engine
        && a.host.trim().eq_ignore_ascii_case(b.host.trim())
        && a.port == b.port
        && a.database == b.database
}

#[derive(Default, Serialize, Deserialize)]
struct SpacesFile {
    spaces: Vec<Space>,
}

/// An opened space: its database and the local user inside it.
#[derive(Clone)]
pub struct OpenSpace {
    pub db: DatabaseConnection,
    pub user_id: Uuid,
    /// Remote spaces: the sync of this copy with the server.
    pub sync: Option<Arc<SyncHandle>>,
}

impl OpenSpace {
    /// Hold while changing a remote space's copy (a pull waits meanwhile).
    pub async fn write_lock(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        match &self.sync {
            Some(handle) => Some(handle.write_lock.lock().await),
            None => None,
        }
    }

    /// Queue a change for the server (remote spaces only), in the change's transaction.
    pub async fn queue<C: ConnectionTrait>(
        &self,
        db: &C,
        document_id: Option<Uuid>,
        command: &str,
        args: serde_json::Value,
    ) -> AppResult<()> {
        if self.sync.is_some() {
            sync::queue(db, document_id, command, args).await?;
        }
        Ok(())
    }

    /// A change was made: sync soon.
    pub fn changed(&self) {
        if let Some(handle) = &self.sync {
            handle.changed();
        }
    }
}

pub struct Spaces {
    config_path: PathBuf,
    data_dir: PathBuf,
    /// `DATABASE_URL` from the environment: a dev/CI override for the first space.
    first_space_override: Option<DbConfig>,
    list: Mutex<Vec<Space>>,
    open: AsyncMutex<HashMap<String, OpenSpace>>,
    remotes: Mutex<HashMap<String, RemoteSpace>>,
    /// Where sync status changes go (the app sends them to its window).
    on_sync_status: OnceLock<sync::StatusListener>,
}

fn validate_name(name: &str) -> AppResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(AppError::Invalid("Space name must be 1–100 characters".into()));
    }
    Ok(name.to_string())
}

fn validate_color(color: &str) -> AppResult<String> {
    let ok = color.len() == 7 && color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !ok {
        return Err(AppError::Invalid("Colour must look like #3b82f6".into()));
    }
    Ok(color.to_lowercase())
}

/// Same file, ignoring case and separator differences (Windows paths).
fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    norm(a) == norm(b)
}

impl Spaces {
    /// Load `spaces.json`, creating it on first run with one "Personal" space
    /// on the existing `notes.db` (so earlier installs keep their notes).
    pub fn load(config_path: PathBuf, data_dir: PathBuf, first_space_override: Option<DbConfig>) -> Result<Self, String> {
        let spaces = match std::fs::read_to_string(&config_path) {
            Ok(text) => {
                serde_json::from_str::<SpacesFile>(&text)
                    .map_err(|e| format!("{} is not valid: {e}", config_path.display()))?
                    .spaces
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("Cannot read {}: {e}", config_path.display())),
        };

        let this = Self {
            config_path,
            data_dir,
            first_space_override,
            list: Mutex::new(spaces),
            open: AsyncMutex::new(HashMap::new()),
            remotes: Mutex::new(HashMap::new()),
            on_sync_status: OnceLock::new(),
        };

        if this.list().is_empty() {
            let personal = Space {
                id: Uuid::new_v4().to_string(),
                name: "Personal".into(),
                color: "#3b82f6".into(),
                path: Some(this.data_dir.join(LEGACY_DB_FILE)),
                server: None,
                remote: None,
            };
            this.list.lock().unwrap_or_else(|e| e.into_inner()).push(personal);
            this.save().map_err(|e| e.to_string())?;
        }
        Ok(this)
    }

    pub fn list(&self) -> Vec<Space> {
        self.list.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn get(&self, id: &str) -> AppResult<Space> {
        self.list()
            .into_iter()
            .find(|s| s.id == id)
            .ok_or(AppError::NotFound("Space"))
    }

    fn save(&self) -> AppResult<()> {
        let file = SpacesFile { spaces: self.list() };
        let text = serde_json::to_string_pretty(&file).map_err(|e| AppError::Internal(e.to_string()))?;
        if let Some(dir) = self.config_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| AppError::Internal(format!("Cannot create config dir: {e}")))?;
        }
        // Write a temp file, then rename, so a crash never leaves half a file.
        let tmp = self.config_path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| AppError::Internal(format!("Cannot write spaces.json: {e}")))?;
        std::fs::rename(&tmp, &self.config_path)
            .map_err(|e| AppError::Internal(format!("Cannot write spaces.json: {e}")))?;
        Ok(())
    }

    fn db_config(&self, space: &Space) -> AppResult<DbConfig> {
        let is_first = self.list().first().is_some_and(|s| s.id == space.id);
        if let (Some(config), true) = (&self.first_space_override, is_first) {
            return Ok(config.clone());
        }
        let url = match (&space.path, &space.server) {
            (Some(path), _) => db::sqlite_url_for(path),
            (None, Some(server)) => server.url(&load_password(&space.id)?)?,
            (None, None) => {
                return Err(AppError::Invalid("This space lives on a Note Taker server; it has no local database".into()))
            }
        };
        Ok(DbConfig { url, max_connections: None })
    }

    async fn connect(config: &DbConfig, path: Option<&Path>) -> AppResult<OpenSpace> {
        if let Some(dir) = path.and_then(Path::parent) {
            std::fs::create_dir_all(dir)
                .map_err(|e| AppError::Invalid(format!("Cannot create folder {}: {e}", dir.display())))?;
        }
        let db = db::connect(config).await?;
        let user = auth_service::ensure_local_user(&db).await?;
        workspace_service::ensure_default_workspace(&db, user.id).await?;
        Ok(OpenSpace { db, user_id: user.id, sync: None })
    }

    /// Called with each remote space's sync status after every sync.
    pub fn on_sync_status(&self, listener: sync::StatusListener) {
        let _ = self.on_sync_status.set(listener);
    }

    /// The space's database, opening it (and creating it on first use) if needed.
    pub async fn open(&self, id: &str) -> AppResult<OpenSpace> {
        let mut open = self.open.lock().await;
        if let Some(space) = open.get(id) {
            return Ok(space.clone());
        }
        let space = self.get(id)?;
        let opened = match &space.remote {
            Some(settings) => self.open_remote(&space, settings).await?,
            None => Self::connect(&self.db_config(&space)?, space.path.as_deref()).await?,
        };
        open.insert(space.id, opened.clone());
        Ok(opened)
    }

    /// A remote space: the device's copy, synced from the server the first
    /// time (which needs the server), then kept in sync in the background.
    async fn open_remote(&self, space: &Space, settings: &RemoteSettings) -> AppResult<OpenSpace> {
        let path = sync::cache_path(&self.data_dir, &space.id);
        std::fs::create_dir_all(&self.data_dir)
            .map_err(|e| AppError::Invalid(format!("Cannot create folder {}: {e}", self.data_dir.display())))?;
        let db = db::connect(&DbConfig { url: db::sqlite_url_for(&path), max_connections: None }).await?;
        let user = auth_service::ensure_local_user(&db).await?;
        sync::prepare(&db, user.id, settings.workspace_id, &space.name).await?;

        let handle = SyncHandle::new(&space.id, settings.workspace_id, &settings.url);
        if sync::last_sync(&db).await?.is_none() {
            let status = sync::sync_once(&handle, &db).await;
            if sync::last_sync(&db).await?.is_none() {
                let _ = db.close().await;
                let _ = std::fs::remove_file(&path);
                return Err(match status.state {
                    "signedOut" => AppError::Unauthenticated,
                    _ => AppError::Unreachable(status.message.unwrap_or_else(|| "Couldn't sync this space".into())),
                });
            }
        }
        sync::spawn(handle.clone(), db.clone(), self.on_sync_status.get().cloned());
        Ok(OpenSpace { db, user_id: user.id, sync: Some(handle) })
    }

    async fn close(&self, id: &str) {
        if let Some(space) = self.open.lock().await.remove(id) {
            if let Some(handle) = &space.sync {
                handle.stop();
            }
            let _ = space.db.close().await;
        }
    }

    /// Refuse when a remote space's copy has changes the server hasn't got yet.
    async fn ensure_nothing_waiting(&self, id: &str) -> AppResult<()> {
        let path = sync::cache_path(&self.data_dir, id);
        if !path.exists() {
            return Ok(());
        }
        let config = DbConfig { url: db::sqlite_url_for(&path), max_connections: None };
        let waiting = match self.open.lock().await.get(id) {
            Some(open) => sync::pending(&open.db).await?,
            None => {
                let cache = db::connect(&config).await?;
                let waiting = sync::pending(&cache).await.unwrap_or(0);
                let _ = cache.close().await;
                waiting
            }
        };
        if waiting > 0 {
            return Err(AppError::Invalid(format!(
                "{waiting} change(s) in this space haven't reached the server yet. Connect to the server and \
                 wait for the space to sync first."
            )));
        }
        Ok(())
    }

    /// A remote space's sync status (`None` for other spaces or when not open).
    pub async fn sync_status(&self, id: &str) -> Option<sync::SyncStatus> {
        self.open.lock().await.get(id)?.sync.as_ref().map(|h| h.status())
    }

    fn ensure_path_unused(&self, path: &Path, except_id: Option<&str>) -> AppResult<()> {
        let taken = self
            .list()
            .iter()
            .any(|s| Some(s.id.as_str()) != except_id && s.path.as_deref().is_some_and(|p| same_path(p, path)));
        if taken {
            return Err(AppError::Invalid("Another space already uses that file".into()));
        }
        Ok(())
    }

    /// Create a space. `path` is an existing SQLite file to open, or a new file to
    /// create; without it the file goes in the app data dir.
    pub async fn create(&self, name: &str, color: &str, path: Option<PathBuf>) -> AppResult<Space> {
        let id = Uuid::new_v4().to_string();
        let path = path.unwrap_or_else(|| self.data_dir.join(format!("space-{id}.db")));
        self.ensure_path_unused(&path, None)?;
        let space = Space { id, name: validate_name(name)?, color: validate_color(color)?, path: Some(path), server: None, remote: None };

        self.list.lock().unwrap_or_else(|e| e.into_inner()).push(space.clone());
        // Open right away, so a bad location or a file that isn't a notes
        // database is reported now, not on first use.
        if let Err(e) = self.open(&space.id).await {
            self.list.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| s.id != space.id);
            return Err(e);
        }
        self.save()?;
        Ok(space)
    }

    /// Rename or recolour a space. A remote space's server workspace is renamed too,
    /// so the web app and other computers show the same name.
    pub async fn update(&self, id: &str, name: &str, color: &str) -> AppResult<Space> {
        let (name, color) = (validate_name(name)?, validate_color(color)?);
        if self.get(id)?.name != name {
            if let Some(remote) = self.remote(id)? {
                let args = serde_json::json!({ "id": remote.workspace_id, "name": name });
                remote.client.call::<WorkspaceResponse>("rename_workspace", args).await?;
            }
        }
        let updated = {
            let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
            let space = list.iter_mut().find(|s| s.id == id).ok_or(AppError::NotFound("Space"))?;
            space.name = name;
            space.color = color;
            space.clone()
        };
        self.save()?;
        Ok(updated)
    }

    fn ensure_server_unused(&self, settings: &ServerSettings, except_id: Option<&str>) -> AppResult<()> {
        let taken = self.list().iter().any(|s| {
            Some(s.id.as_str()) != except_id && s.server.as_ref().is_some_and(|other| same_server(other, settings))
        });
        if taken {
            return Err(AppError::Invalid("Another space already uses that database".into()));
        }
        Ok(())
    }

    /// Check that the server is reachable with these settings, and whether the
    /// database exists. An empty `password` with a `space_id` uses that space's
    /// saved password (the settings form leaves the field empty to keep it).
    pub async fn test_server(
        &self,
        settings: &ServerSettings,
        password: &str,
        space_id: Option<&str>,
    ) -> AppResult<ServerCheck> {
        let password = match (password.is_empty(), space_id) {
            (true, Some(id)) => load_password(id)?,
            _ => password.to_string(),
        };
        let database_exists = server::database_exists(&settings.url(&password)?).await?;
        Ok(ServerCheck { database_exists })
    }

    /// Create a space whose notes live in a database on a PostgreSQL or MariaDB
    /// server. With `create_database`, the database is created if it's missing.
    pub async fn create_server(
        &self,
        name: &str,
        color: &str,
        settings: ServerSettings,
        password: &str,
        create_database: bool,
    ) -> AppResult<Space> {
        let url = settings.url(password)?;
        self.ensure_server_unused(&settings, None)?;
        let space = Space {
            id: Uuid::new_v4().to_string(),
            name: validate_name(name)?,
            color: validate_color(color)?,
            path: None,
            server: Some(settings),
            remote: None,
        };

        if create_database {
            server::ensure_database(&url).await?;
        } else if !server::database_exists(&url).await? {
            return Err(AppError::Invalid(
                "That database doesn't exist yet. Tick \"Create the database\" or create it on the server first.".into(),
            ));
        }

        save_password(&space.id, password)?;
        self.list.lock().unwrap_or_else(|e| e.into_inner()).push(space.clone());
        // Open right away: runs the migrations and reports problems now.
        if let Err(e) = self.open(&space.id).await {
            self.list.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| s.id != space.id);
            delete_password(&space.id);
            return Err(e);
        }
        self.save()?;
        Ok(space)
    }

    /// Change a server space's connection settings (e.g. a new host or password).
    /// `password: None` keeps the saved one. The space reconnects on next use.
    pub async fn update_server(&self, id: &str, settings: ServerSettings, password: Option<&str>) -> AppResult<Space> {
        let space = self.get(id)?;
        if space.server.is_none() {
            return Err(AppError::Invalid("This space is stored in a local file".into()));
        }
        let password = match password {
            Some(p) => p.to_string(),
            None => load_password(id)?,
        };
        settings.url(&password)?;
        self.ensure_server_unused(&settings, Some(id))?;

        save_password(id, &password)?;
        let updated = {
            let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
            let s = list.iter_mut().find(|s| s.id == id).ok_or(AppError::NotFound("Space"))?;
            s.server = Some(settings);
            s.clone()
        };
        self.save()?;
        self.close(id).await;
        Ok(updated)
    }

    /// The space's server connection if it's a remote space, `None` otherwise.
    /// A missing token (signed out) is `Unauthenticated`.
    pub fn remote(&self, id: &str) -> AppResult<Option<RemoteSpace>> {
        if let Some(cached) = self.remotes.lock().unwrap_or_else(|e| e.into_inner()).get(id) {
            return Ok(Some(cached.clone()));
        }
        let space = self.get(id)?;
        let Some(settings) = space.remote else {
            return Ok(None);
        };
        let token = load_password(id)?;
        if token.is_empty() {
            return Err(AppError::Unauthenticated);
        }
        let remote = RemoteSpace { client: RemoteClient::new(&settings.url, token)?, workspace_id: settings.workspace_id };
        self.remotes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string(), remote.clone());
        Ok(Some(remote))
    }

    /// The server workspace for a space: `keep` if it still exists, else the one
    /// named like the space, else a new one with that name.
    async fn link_workspace(client: &RemoteClient, name: &str, keep: Option<Uuid>) -> AppResult<Uuid> {
        let list: Vec<WorkspaceResponse> = client.call("list_workspaces", serde_json::json!({})).await?;
        if let Some(id) = keep.filter(|id| list.iter().any(|w| w.id == *id)) {
            return Ok(id);
        }
        if let Some(w) = list.iter().find(|w| w.name.trim().eq_ignore_ascii_case(name.trim())) {
            return Ok(w.id);
        }
        let created: WorkspaceResponse = client.call("create_workspace", serde_json::json!({ "name": name })).await?;
        Ok(created.id)
    }

    /// A space on a Note Taker server: sign this device in, then link the
    /// workspace named like the space (created if missing).
    pub async fn create_remote(&self, name: &str, color: &str, url: &str, email: &str, password: &str) -> AppResult<Space> {
        let (name, color) = (validate_name(name)?, validate_color(color)?);
        let url = remote::normalize_url(url)?;
        let email = email.trim().to_string();
        if email.is_empty() {
            return Err(AppError::Invalid("Enter the email of your account on the server".into()));
        }

        let token = remote::sign_in(&url, &email, password, &device_name()).await?;
        let client = RemoteClient::new(&url, token.clone())?;
        let linked = Self::link_workspace(&client, &name, None).await;
        let workspace_id = match linked {
            Ok(id) => id,
            Err(e) => {
                remote::sign_out(&url, &token).await;
                return Err(e);
            }
        };
        let taken = self
            .list()
            .iter()
            .any(|s| s.remote.as_ref().is_some_and(|r| r.url == url && r.workspace_id == workspace_id));
        if taken {
            remote::sign_out(&url, &token).await;
            return Err(AppError::Invalid(
                "Another space already shows that workspace on this server; give this space a different name".into(),
            ));
        }

        let space = Space {
            id: Uuid::new_v4().to_string(),
            name,
            color,
            path: None,
            server: None,
            remote: Some(RemoteSettings { url: url.clone(), email, workspace_id }),
        };
        if let Err(e) = save_password(&space.id, &token) {
            remote::sign_out(&url, &token).await;
            return Err(e);
        }
        self.list.lock().unwrap_or_else(|e| e.into_inner()).push(space.clone());
        self.save()?;
        Ok(space)
    }

    /// "Move to Note Taker server": copy a local-file or database-server space
    /// into an (empty) workspace named like the space on a note-server, then
    /// switch the space to it. The old file or database is left as it was.
    pub async fn move_to_remote(&self, id: &str, url: &str, email: &str, password: &str) -> AppResult<(Space, remote::CopyReport)> {
        let space = self.get(id)?;
        if space.remote.is_some() {
            return Err(AppError::Invalid("This space is already on a Note Taker server".into()));
        }
        if self.first_space_override.is_some() && self.list().first().is_some_and(|s| s.id == id) {
            return Err(AppError::Invalid("This space uses DATABASE_URL and can't be moved".into()));
        }
        let url = remote::normalize_url(url)?;
        let email = email.trim().to_string();
        if email.is_empty() {
            return Err(AppError::Invalid("Enter the email of your account on the server".into()));
        }

        let source = self.open(id).await?;
        let token = remote::sign_in(&url, &email, password, &device_name()).await?;
        let client = RemoteClient::new(&url, token.clone())?;
        let copied = async {
            let workspace_id = Self::link_workspace(&client, &space.name, None).await?;
            let taken = self
                .list()
                .iter()
                .any(|s| s.remote.as_ref().is_some_and(|r| r.url == url && r.workspace_id == workspace_id));
            if taken {
                return Err(AppError::Invalid(
                    "Another space already shows that workspace on this server; rename this space first".into(),
                ));
            }
            let report = remote::copy_to_remote(&source.db, source.user_id, &client, workspace_id).await?;
            Ok((workspace_id, report))
        }
        .await;
        let (workspace_id, report) = match copied {
            Ok(done) => done,
            Err(e) => {
                remote::sign_out(&url, &token).await;
                return Err(e);
            }
        };

        // Switch. The keychain entry now holds the device token (a database
        // password stored there before is replaced; the database itself stays).
        save_password(id, &token)?;
        let moved = {
            let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
            let s = list.iter_mut().find(|s| s.id == id).ok_or(AppError::NotFound("Space"))?;
            s.path = None;
            s.server = None;
            s.remote = Some(RemoteSettings { url, email, workspace_id });
            s.clone()
        };
        self.save()?;
        self.close(id).await;
        self.remotes.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        Ok((moved, report))
    }

    /// Sign in again (e.g. after the device was revoked, or a new server address).
    /// Keeps the same workspace when it still exists; the old token is revoked.
    pub async fn update_remote(&self, id: &str, url: &str, email: &str, password: &str) -> AppResult<Space> {
        let space = self.get(id)?;
        let Some(old) = space.remote.clone() else {
            return Err(AppError::Invalid("This space isn't on a Note Taker server".into()));
        };
        let url = remote::normalize_url(url)?;
        let email = email.trim().to_string();

        let token = remote::sign_in(&url, &email, password, &device_name()).await?;
        let client = RemoteClient::new(&url, token.clone())?;
        let keep = (url == old.url).then_some(old.workspace_id);
        let workspace_id = match Self::link_workspace(&client, &space.name, keep).await {
            Ok(id) => id,
            Err(e) => {
                remote::sign_out(&url, &token).await;
                return Err(e);
            }
        };

        // Another server or workspace: the device's copy belongs to the old one.
        // Changes still waiting for the old one must not be lost or sent to the new one.
        let moved = url != old.url || workspace_id != old.workspace_id;
        if moved {
            if let Err(e) = self.ensure_nothing_waiting(id).await {
                remote::sign_out(&url, &token).await;
                return Err(e);
            }
        }

        if let Ok(old_token) = load_password(id) {
            if !old_token.is_empty() {
                remote::sign_out(&old.url, &old_token).await;
            }
        }
        save_password(id, &token)?;
        let updated = {
            let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
            let s = list.iter_mut().find(|s| s.id == id).ok_or(AppError::NotFound("Space"))?;
            s.remote = Some(RemoteSettings { url, email, workspace_id });
            s.clone()
        };
        self.save()?;
        self.remotes.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        if moved {
            self.close(id).await;
            let _ = std::fs::remove_file(sync::cache_path(&self.data_dir, id));
        }
        Ok(updated)
    }

    /// Remove a space from the list. Its data is kept: the SQLite file stays on
    /// disk, and a server database is left untouched. A saved password is deleted.
    pub async fn remove(&self, id: &str) -> AppResult<()> {
        let space = self.get(id)?;
        if self.list().len() == 1 {
            return Err(AppError::Invalid("You can't remove the only space".into()));
        }
        // Changes made offline would be lost with the device's copy.
        if space.remote.is_some() {
            self.ensure_nothing_waiting(id).await?;
        }
        self.close(id).await;
        self.remotes.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        self.list.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| s.id != id);
        self.save()?;
        if space.remote.is_some() {
            let _ = std::fs::remove_file(sync::cache_path(&self.data_dir, id));
        }
        if let Some(remote) = &space.remote {
            if let Ok(token) = load_password(id) {
                remote::sign_out(&remote.url, &token).await;
            }
        }
        if space.server.is_some() || space.remote.is_some() {
            delete_password(id);
        }
        Ok(())
    }

    /// Move a space's database to `new_path`: copy it with `VACUUM INTO`, check
    /// that every table has the same row count, then switch over. The old file
    /// is kept until the user deletes it.
    pub async fn move_file(&self, id: &str, new_path: PathBuf) -> AppResult<Space> {
        let space = self.get(id)?;
        if space.remote.is_some() {
            return Err(AppError::Invalid("Spaces on a Note Taker server can't be moved yet".into()));
        }
        if space.path.is_none() {
            return Err(AppError::Invalid("This space is stored on a database server, not in a file".into()));
        }
        if self.first_space_override.is_some() && self.list().first().is_some_and(|s| s.id == id) {
            return Err(AppError::Invalid("This space uses DATABASE_URL and can't be moved".into()));
        }
        if new_path.exists() {
            return Err(AppError::Invalid("A file already exists there; choose a new file name".into()));
        }
        self.ensure_path_unused(&new_path, Some(id))?;
        if let Some(dir) = new_path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| AppError::Invalid(format!("Cannot create folder {}: {e}", dir.display())))?;
        }

        let old = self.open(id).await?;
        // SQLite-only by design: spaces in this phase are always SQLite files.
        old.db
            .execute(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "VACUUM INTO ?",
                [new_path.to_string_lossy().to_string().into()],
            ))
            .await?;

        let config = DbConfig { url: db::sqlite_url_for(&new_path), max_connections: None };
        let new = Self::connect(&config, None).await?;
        if row_counts(&old.db).await? != row_counts(&new.db).await? {
            let _ = new.db.close().await;
            let _ = std::fs::remove_file(&new_path);
            return Err(AppError::Internal("The copy didn't match the original; nothing was changed".into()));
        }

        let moved = {
            let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
            let s = list.iter_mut().find(|s| s.id == space.id).ok_or(AppError::NotFound("Space"))?;
            s.path = Some(new_path);
            s.clone()
        };
        self.save()?;
        let mut open = self.open.lock().await;
        if let Some(previous) = open.insert(space.id, new) {
            let _ = previous.db.close().await;
        }
        Ok(moved)
    }

    /// Copy the space's notes into `target` (already migrated, must be empty),
    /// check the copy, and switch the space to it with `apply`. The old storage
    /// is left as it was.
    async fn move_storage(
        &self,
        id: &str,
        target_config: &DbConfig,
        apply: impl FnOnce(&mut Space),
    ) -> AppResult<Space> {
        let source = self.open(id).await?;
        let target_db = db::connect(target_config).await?;
        if let Err(e) = note_core::transfer::copy_all(&source.db, &target_db).await {
            let _ = target_db.close().await;
            return Err(e);
        }
        let user = auth_service::ensure_local_user(&target_db).await?;
        let target = OpenSpace { db: target_db, user_id: user.id, sync: None };

        let moved = {
            let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
            let s = list.iter_mut().find(|s| s.id == id).ok_or(AppError::NotFound("Space"))?;
            apply(s);
            s.clone()
        };
        self.save()?;
        let mut open = self.open.lock().await;
        if let Some(previous) = open.insert(id.to_string(), target) {
            let _ = previous.db.close().await;
        }
        Ok(moved)
    }

    /// "Move to database server": copy a file space into a database on a server
    /// (created if missing and `create_database`), then use that. The file stays.
    pub async fn move_to_server(
        &self,
        id: &str,
        settings: ServerSettings,
        password: &str,
        create_database: bool,
    ) -> AppResult<Space> {
        let space = self.get(id)?;
        if space.remote.is_some() {
            return Err(AppError::Invalid("Spaces on a Note Taker server can't be moved yet".into()));
        }
        if space.path.is_none() {
            return Err(AppError::Invalid("This space is already on a database server".into()));
        }
        if self.first_space_override.is_some() && self.list().first().is_some_and(|s| s.id == id) {
            return Err(AppError::Invalid("This space uses DATABASE_URL and can't be moved".into()));
        }
        let url = settings.url(password)?;
        self.ensure_server_unused(&settings, Some(id))?;
        if create_database {
            server::ensure_database(&url).await?;
        } else if !server::database_exists(&url).await? {
            return Err(AppError::Invalid(
                "That database doesn't exist yet. Tick \"Create the database\" or create it on the server first.".into(),
            ));
        }

        save_password(id, password)?;
        let config = DbConfig { url, max_connections: None };
        let result = self
            .move_storage(id, &config, |s| {
                s.path = None;
                s.server = Some(settings);
            })
            .await;
        if result.is_err() {
            delete_password(id);
        }
        result
    }

    /// "Move to a local file": copy a server space into a new SQLite file, then
    /// use that. The server database stays as it was.
    pub async fn move_to_file(&self, id: &str, new_path: PathBuf) -> AppResult<Space> {
        let space = self.get(id)?;
        if space.remote.is_some() {
            return Err(AppError::Invalid("Spaces on a Note Taker server can't be moved yet".into()));
        }
        if space.server.is_none() {
            return Err(AppError::Invalid("This space is already a local file; use Move file".into()));
        }
        if new_path.exists() {
            return Err(AppError::Invalid("A file already exists there; choose a new file name".into()));
        }
        self.ensure_path_unused(&new_path, Some(id))?;
        if let Some(dir) = new_path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| AppError::Invalid(format!("Cannot create folder {}: {e}", dir.display())))?;
        }

        let config = DbConfig { url: db::sqlite_url_for(&new_path), max_connections: None };
        let result = self
            .move_storage(id, &config, |s| {
                s.path = Some(new_path.clone());
                s.server = None;
            })
            .await;
        match result {
            Ok(space) => {
                delete_password(id);
                Ok(space)
            }
            Err(e) => {
                // Don't leave a half-made file behind (the copy is one transaction, but the
                // file itself was created by connecting).
                let _ = std::fs::remove_file(&new_path);
                Err(e)
            }
        }
    }
}

async fn row_counts(db: &DatabaseConnection) -> AppResult<[u64; 4]> {
    Ok([
        users::Entity::find().count(db).await?,
        workspaces::Entity::find().count(db).await?,
        documents::Entity::find().count(db).await?,
        blocks::Entity::find().count(db).await?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use note_core::services::document_service;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("note-taker-spaces-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn load(dir: &Path) -> Spaces {
        Spaces::load(dir.join("config").join("spaces.json"), dir.join("data"), None).unwrap()
    }

    async fn workspace_id(space: &OpenSpace) -> Uuid {
        workspace_service::list_user_workspaces(&space.db, space.user_id).await.unwrap()[0].id
    }

    #[test]
    fn first_run_creates_personal_on_the_legacy_file_and_persists() {
        let dir = temp_dir();
        let spaces = load(&dir);
        let list = spaces.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Personal");
        assert_eq!(list[0].path, Some(dir.join("data").join(LEGACY_DB_FILE)));
        assert_eq!(load(&dir).list(), list, "reloading gives the same spaces");
    }

    #[test]
    fn spaces_are_isolated_and_survive_a_restart() {
        tauri::async_runtime::block_on(async {
            let dir = temp_dir();
            let spaces = load(&dir);
            let personal = spaces.list()[0].id.clone();
            let work = spaces.create("Work", "#EF4444", None).await.unwrap();
            assert_eq!(work.color, "#ef4444");

            let p = spaces.open(&personal).await.unwrap();
            let ws = workspace_id(&p).await;
            document_service::create_document(&p.db, p.user_id, ws, "Private note", None).await.unwrap();

            let w = spaces.open(&work.id).await.unwrap();
            let work_ws = workspace_id(&w).await;
            assert!(document_service::list_documents(&w.db, w.user_id, work_ws).await.unwrap().is_empty());

            let reloaded = load(&dir);
            assert_eq!(reloaded.list().len(), 2);
            let p2 = reloaded.open(&personal).await.unwrap();
            let docs = document_service::list_documents(&p2.db, p2.user_id, workspace_id(&p2).await).await.unwrap();
            assert_eq!(docs.len(), 1);
        });
    }

    #[test]
    fn creating_validates_input_and_rejects_a_file_already_in_use() {
        tauri::async_runtime::block_on(async {
            let dir = temp_dir();
            let spaces = load(&dir);
            let used = spaces.list()[0].path.clone();
            assert!(matches!(spaces.create("Dup", "#000000", used).await, Err(AppError::Invalid(_))));
            assert!(matches!(spaces.create("  ", "#000000", None).await, Err(AppError::Invalid(_))));
            assert!(matches!(spaces.create("Bad colour", "blue", None).await, Err(AppError::Invalid(_))));
            assert_eq!(spaces.list().len(), 1, "failed creates leave the list unchanged");
        });
    }

    #[test]
    fn opening_an_existing_file_creates_a_space_with_its_notes() {
        tauri::async_runtime::block_on(async {
            let dir = temp_dir();
            let spaces = load(&dir);
            let school = spaces.create("School", "#22c55e", Some(dir.join("elsewhere").join("school.db"))).await.unwrap();
            let s = spaces.open(&school.id).await.unwrap();
            document_service::create_document(&s.db, s.user_id, workspace_id(&s).await, "Lecture 1", None)
                .await
                .unwrap();
            spaces.remove(&school.id).await.unwrap();
            let school_path = school.path.clone().unwrap();
            assert!(school_path.exists(), "removing a space keeps its file");

            let again = spaces.create("School again", "#22c55e", Some(school_path)).await.unwrap();
            let a = spaces.open(&again.id).await.unwrap();
            let docs = document_service::list_documents(&a.db, a.user_id, workspace_id(&a).await).await.unwrap();
            assert_eq!(docs[0].title, "Lecture 1");
        });
    }

    #[test]
    fn moving_a_file_copies_verifies_and_keeps_the_old_file() {
        tauri::async_runtime::block_on(async {
            let dir = temp_dir();
            let spaces = load(&dir);
            let id = spaces.list()[0].id.clone();
            let old_path = spaces.list()[0].path.clone().unwrap();
            let s = spaces.open(&id).await.unwrap();
            document_service::create_document(&s.db, s.user_id, workspace_id(&s).await, "Keep me", None)
                .await
                .unwrap();

            let target = dir.join("moved").join("personal.db");
            let moved = spaces.move_file(&id, target.clone()).await.unwrap();
            assert_eq!(moved.path, Some(target.clone()));
            assert!(old_path.exists(), "old file is kept");

            let reloaded = load(&dir);
            assert_eq!(reloaded.list()[0].path, Some(target.clone()));
            let m = reloaded.open(&id).await.unwrap();
            let docs = document_service::list_documents(&m.db, m.user_id, workspace_id(&m).await).await.unwrap();
            assert_eq!(docs[0].title, "Keep me");

            assert!(matches!(spaces.move_file(&id, target).await, Err(AppError::Invalid(_))), "won't overwrite");
        });
    }

    #[test]
    fn moving_storage_copies_notes_switches_and_keeps_the_original() {
        tauri::async_runtime::block_on(async {
            let dir = temp_dir();
            let spaces = load(&dir);
            let id = spaces.list()[0].id.clone();
            let old_path = spaces.list()[0].path.clone().unwrap();
            let s = spaces.open(&id).await.unwrap();
            let ws = workspace_id(&s).await;
            let parent = document_service::create_document(&s.db, s.user_id, ws, "Parent", None).await.unwrap();
            document_service::create_document(&s.db, s.user_id, ws, "Child", Some(parent.id)).await.unwrap();

            let target = dir.join("copy").join("moved.db");
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            let config = DbConfig { url: db::sqlite_url_for(&target), max_connections: None };
            let moved = spaces
                .move_storage(&id, &config, |sp| sp.path = Some(target.clone()))
                .await
                .unwrap();
            assert_eq!(moved.path, Some(target.clone()));
            assert!(old_path.exists(), "original kept");

            let m = spaces.open(&id).await.unwrap();
            let docs = document_service::list_documents(&m.db, m.user_id, workspace_id(&m).await).await.unwrap();
            assert_eq!(docs.len(), 2);
            assert!(docs.iter().any(|d| d.title == "Child" && d.parent_id == Some(parent.id)), "tree kept");

            // A second move into the same (now non-empty) database is refused.
            let again = spaces.move_storage(&id, &config, |_| {}).await;
            assert!(matches!(again, Err(AppError::Invalid(_))));
        });
    }

    /// A real note-server on a random local port (in-memory SQLite).
    async fn start_note_server() -> String {
        let db = db::connect(&DbConfig { url: "sqlite::memory:".into(), max_connections: None }).await.unwrap();
        let config = note_server::Config {
            registration_open: false,
            session_ttl: chrono::Duration::days(1),
            cookie_secure: false,
            web_dir: None,
        };
        let app = note_server::app(note_server::AppState::new(db, config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tauri::async_runtime::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[test]
    fn remote_space_talks_to_a_real_note_server() {
        use note_core::api::{BlockResponse, DocumentResponse};
        use note_core::services::block_service::BlockInput;
        use serde_json::json;

        let _ = rustls::crypto::ring::default_provider().install_default();
        tauri::async_runtime::block_on(async {
            let base = start_note_server().await;
            remote::check_server(&base).await.expect("reachable Note Taker server");

            // First-run setup in the "browser".
            let setup = reqwest::Client::new()
                .post(format!("{base}/api/auth/setup"))
                .header("X-Requested-With", "note-taker")
                .json(&json!({ "email": "me@example.com", "displayName": "Me", "password": "correct horse battery" }))
                .send()
                .await
                .unwrap();
            assert!(setup.status().is_success());

            assert!(matches!(
                remote::sign_in(&base, "me@example.com", "wrong", "test").await,
                Err(AppError::InvalidCredentials)
            ));
            let token = remote::sign_in(&base, "me@example.com", "correct horse battery", "test").await.unwrap();
            let client = RemoteClient::new(&base, token.clone()).unwrap();

            // Link: creates "Personal" next to the default workspace, then finds it again.
            let ws = Spaces::link_workspace(&client, "Personal", None).await.unwrap();
            assert_eq!(Spaces::link_workspace(&client, "personal", None).await.unwrap(), ws, "found by name");
            assert_eq!(Spaces::link_workspace(&client, "Other", Some(ws)).await.unwrap(), ws, "kept when it exists");
            let all: Vec<WorkspaceResponse> = client.call("list_workspaces", json!({})).await.unwrap();
            assert_eq!(all.len(), 2);

            // Notes round-trip through the server.
            let doc: DocumentResponse = client
                .call("create_document", json!({ "workspaceId": ws, "title": "Remote page", "parentId": null }))
                .await
                .unwrap();
            let content = json!({ "type": "paragraph", "content": [{ "type": "text", "text": "over HTTPS" }] });
            let blocks = vec![BlockInput { id: None, block_type: "paragraph".into(), content: content.clone() }];
            client
                .call::<serde_json::Value>("save_document_blocks", json!({ "documentId": doc.id, "blocks": blocks }))
                .await
                .unwrap();
            let back: Vec<BlockResponse> = client.call("get_document_blocks", json!({ "documentId": doc.id })).await.unwrap();
            assert_eq!(back[0].content, content);

            // Rename (desktop rename of a remote space) and remove (web app) a workspace.
            let renamed: WorkspaceResponse =
                client.call("rename_workspace", json!({ "id": ws, "name": "Home" })).await.unwrap();
            assert_eq!(renamed.name, "Home");
            client.call::<()>("delete_workspace", json!({ "id": ws })).await.unwrap();
            let left: Vec<WorkspaceResponse> = client.call("list_workspaces", json!({})).await.unwrap();
            assert_eq!(left.len(), 1);

            // Signed out: the same client now gets "unauthenticated".
            remote::sign_out(&base, &token).await;
            let after = client.call::<Vec<WorkspaceResponse>>("list_workspaces", json!({})).await;
            assert!(matches!(after, Err(AppError::Unauthenticated)));
        });
    }

    #[test]
    fn copying_a_space_to_the_server_keeps_tree_links_and_trash() {
        use note_core::api::{BlockResponse, DocumentResponse};
        use note_core::services::block_service::{self, BlockInput};
        use serde_json::json;

        let _ = rustls::crypto::ring::default_provider().install_default();
        tauri::async_runtime::block_on(async {
            // Local source: A > B > C, C links to B (inside a list item), D (trashed) > E.
            let local = db::connect(&DbConfig { url: "sqlite::memory:".into(), max_connections: None }).await.unwrap();
            let user = auth_service::ensure_local_user(&local).await.unwrap();
            let ws = workspace_service::ensure_default_workspace(&local, user.id).await.unwrap();
            let a = document_service::create_document(&local, user.id, ws.id, "A", None).await.unwrap();
            let b = document_service::create_document(&local, user.id, ws.id, "B", Some(a.id)).await.unwrap();
            let c = document_service::create_document(&local, user.id, ws.id, "C", Some(b.id)).await.unwrap();
            let d = document_service::create_document(&local, user.id, ws.id, "D", None).await.unwrap();
            document_service::create_document(&local, user.id, ws.id, "E", Some(d.id)).await.unwrap();
            document_service::archive_document(&local, user.id, d.id).await.unwrap();
            let link = json!({
                "type": "bulletListItem",
                "content": [{ "type": "text", "text": "see" }],
                "children": [{ "type": "pageLink", "props": { "pageId": b.id.to_string() }, "children": [] }]
            });
            let text = json!({ "type": "paragraph", "content": [{ "type": "text", "text": "hello" }] });
            let photo = note_core::services::attachment_service::create_attachment(
                &local, user.id, ws.id, "photo.png", "image/png", vec![137, 80, 78, 71],
            )
            .await
            .unwrap();
            let image = json!({ "type": "image", "props": { "url": format!("notetaker-file:{}", photo.id) } });
            block_service::save_document_blocks(&local, user.id, c.id, vec![
                BlockInput { id: None, block_type: "paragraph".into(), content: text },
                BlockInput { id: None, block_type: "bulletListItem".into(), content: link },
                BlockInput { id: None, block_type: "image".into(), content: image },
            ])
            .await
            .unwrap();

            // Server with an account.
            let base = start_note_server().await;
            reqwest::Client::new()
                .post(format!("{base}/api/auth/setup"))
                .header("X-Requested-With", "note-taker")
                .json(&json!({ "email": "me@example.com", "displayName": "Me", "password": "correct horse battery" }))
                .send()
                .await
                .unwrap();
            let token = remote::sign_in(&base, "me@example.com", "correct horse battery", "test").await.unwrap();
            let client = RemoteClient::new(&base, token).unwrap();
            let target = Spaces::link_workspace(&client, "Personal", None).await.unwrap();

            let report = remote::copy_to_remote(&local, user.id, &client, target).await.unwrap();
            assert_eq!(report, remote::CopyReport { pages: 5, blocks: 3, files: 1 });

            let live: Vec<DocumentResponse> = client.call("list_documents", json!({ "workspaceId": target })).await.unwrap();
            let trash: Vec<DocumentResponse> =
                client.call("list_archived_documents", json!({ "workspaceId": target })).await.unwrap();
            let by_title = |t: &str| live.iter().chain(trash.iter()).find(|p| p.title == t).unwrap();
            let (na, nb, nc) = (by_title("A"), by_title("B"), by_title("C"));
            assert_eq!(nb.parent_id, Some(na.id), "tree kept");
            assert_eq!(nc.parent_id, Some(nb.id), "tree kept");
            assert_eq!(
                trash.iter().map(|p| p.title.as_str()).collect::<std::collections::BTreeSet<_>>(),
                ["D", "E"].into_iter().collect(),
                "trash kept"
            );

            let blocks: Vec<BlockResponse> = client.call("get_document_blocks", json!({ "documentId": nc.id })).await.unwrap();
            let linked = &blocks[1].content["children"][0]["props"]["pageId"];
            assert_eq!(linked, &json!(nb.id.to_string()), "page link points at the copied page");
            let url = blocks[2].content["props"]["url"].as_str().unwrap();
            let new_file = uuid::Uuid::parse_str(url.strip_prefix("notetaker-file:").unwrap()).unwrap();
            assert_ne!(new_file, photo.id, "image points at the uploaded copy");
            let (mime, _, data) = client.download(new_file).await.unwrap();
            assert_eq!((mime.as_str(), data), ("image/png", vec![137, 80, 78, 71]));

            // A second copy into the same (now non-empty) workspace is refused.
            let again = remote::copy_to_remote(&local, user.id, &client, target).await;
            assert!(matches!(again, Err(AppError::Invalid(_))));
        });
    }

    #[test]
    fn the_only_space_cannot_be_removed() {
        tauri::async_runtime::block_on(async {
            let dir = temp_dir();
            let spaces = load(&dir);
            let id = spaces.list()[0].id.clone();
            assert!(matches!(spaces.remove(&id).await, Err(AppError::Invalid(_))));
        });
    }

    /// Offline sync (sync.rs) against a real note-server: a first pull, changes
    /// made offline sent in order, a conflict saved as a copy, files uploaded
    /// with their IDs, pages deleted on the server, an unreachable server, and
    /// the outbox surviving a restart.
    #[test]
    fn remote_copy_syncs_offline_changes_and_keeps_conflicts() {
        use note_core::api::{BlockResponse, DocumentResponse};
        use note_core::services::block_service::{self, BlockInput};
        use note_core::services::{attachment_service, search_service};
        use sea_orm::TransactionTrait;
        use serde_json::{json, Value};

        let para = |text: &str| BlockInput {
            id: None,
            block_type: "paragraph".into(),
            content: json!({ "type": "paragraph", "content": [{ "type": "text", "text": text, "styles": {} }] }),
        };
        let text_of = |blocks: &[BlockResponse]| -> String {
            blocks.iter().map(|b| b.content["content"][0]["text"].as_str().unwrap_or("").to_string()).collect()
        };

        let _ = rustls::crypto::ring::default_provider().install_default();
        tauri::async_runtime::block_on(async {
            // Server with an account, a workspace and two pages.
            let base = start_note_server().await;
            reqwest::Client::new()
                .post(format!("{base}/api/auth/setup"))
                .header("X-Requested-With", "note-taker")
                .json(&json!({ "email": "me@example.com", "displayName": "Me", "password": "correct horse battery" }))
                .send()
                .await
                .unwrap();
            let token = remote::sign_in(&base, "me@example.com", "correct horse battery", "test").await.unwrap();
            let server = RemoteClient::new(&base, token).unwrap();
            let ws = Spaces::link_workspace(&server, "Personal", None).await.unwrap();
            let create = |title: &str| json!({ "workspaceId": ws, "title": title, "parentId": null });
            let shared: DocumentResponse = server.call("create_document", create("Shared")).await.unwrap();
            let other: DocumentResponse = server.call("create_document", create("Other")).await.unwrap();
            server
                .call::<Value>("save_document_blocks", json!({ "documentId": shared.id, "blocks": [para("version one")] }))
                .await
                .unwrap();

            // The device's copy, in a file (to reopen it later).
            let dir = temp_dir();
            let path = dir.join("remote-test.db");
            let config = DbConfig { url: db::sqlite_url_for(&path), max_connections: None };
            let cache = db::connect(&config).await.unwrap();
            let user = auth_service::ensure_local_user(&cache).await.unwrap();
            sync::prepare(&cache, user.id, ws, "Personal").await.unwrap();
            let handle = SyncHandle::new("test-space", ws, &base);
            let space = OpenSpace { db: cache.clone(), user_id: user.id, sync: Some(handle.clone()) };

            // First sync: the copy has the server's pages, searchable.
            let status = sync::sync_with(&handle, &cache, Ok(server.clone())).await;
            assert_eq!(status.state, "synced");
            assert_eq!(status.changed_documents.len(), 2);
            let local = document_service::list_documents(&cache, user.id, ws).await.unwrap();
            assert_eq!(local.len(), 2);
            let hits = search_service::search_documents(&cache, user.id, ws, "version").await.unwrap();
            assert_eq!(hits.len(), 1);

            // Offline: a new page with text and an image, a rename, and an edit of "Shared".
            let txn = cache.begin().await.unwrap();
            let page = document_service::create_document(&txn, user.id, ws, "Made offline", None).await.unwrap();
            let args = json!({ "workspaceId": ws, "title": "Made offline", "parentId": null, "id": page.id });
            space.queue(&txn, Some(page.id), "create_document", args).await.unwrap();
            let photo = attachment_service::create_attachment(&txn, user.id, ws, "p.png", "image/png", vec![1, 2, 3])
                .await
                .unwrap();
            space.queue(&txn, None, "upload_attachment", json!({ "id": photo.id })).await.unwrap();
            let image = BlockInput {
                id: None,
                block_type: "image".into(),
                content: json!({ "type": "image", "props": { "url": format!("notetaker-file:{}", photo.id) } }),
            };
            let blocks = vec![para("written offline"), image];
            let args = json!({ "documentId": page.id, "blocks": blocks });
            block_service::save_document_blocks(&txn, user.id, page.id, blocks).await.unwrap();
            space.queue(&txn, Some(page.id), "save_document_blocks", args).await.unwrap();
            document_service::update_document_title(&txn, user.id, other.id, "Other renamed").await.unwrap();
            let args = json!({ "id": other.id, "title": "Other renamed" });
            space.queue(&txn, Some(other.id), "update_document_title", args).await.unwrap();
            for text in ["mine, draft", "mine, final"] {
                // Two autosaves: the second replaces the first in the outbox.
                let args = json!({ "documentId": shared.id, "blocks": [para(text)] });
                block_service::save_document_blocks(&txn, user.id, shared.id, vec![para(text)]).await.unwrap();
                space.queue(&txn, Some(shared.id), "save_document_blocks", args).await.unwrap();
            }
            txn.commit().await.unwrap();
            assert_eq!(sync::pending(&cache).await.unwrap(), 5);

            // No server: nothing is lost, the space reports offline.
            let unreachable = RemoteClient::new("http://127.0.0.1:9", "token".into()).unwrap();
            let status = sync::sync_with(&handle, &cache, Ok(unreachable)).await;
            assert_eq!(status.state, "offline");
            assert_eq!(status.pending, 5);

            // The outbox survives a restart.
            cache.close().await.unwrap();
            let cache = db::connect(&config).await.unwrap();
            assert_eq!(sync::pending(&cache).await.unwrap(), 5);

            // Meanwhile another device changed "Shared".
            server
                .call::<Value>("save_document_blocks", json!({ "documentId": shared.id, "blocks": [para("theirs")] }))
                .await
                .unwrap();

            // Back online.
            let status = sync::sync_with(&handle, &cache, Ok(server.clone())).await;
            assert_eq!((status.state, status.pending, status.message.clone()), ("synced", 0, None));

            let on_server: Vec<DocumentResponse> = server.call("list_documents", json!({ "workspaceId": ws })).await.unwrap();
            let titles: Vec<&str> = on_server.iter().map(|d| d.title.as_str()).collect();
            assert!(titles.contains(&"Made offline") && titles.contains(&"Other renamed"), "{titles:?}");
            let made = on_server.iter().find(|d| d.title == "Made offline").unwrap();
            assert_eq!(made.id, page.id, "pages made offline keep their ID");
            let copy = on_server.iter().find(|d| d.title.starts_with("Shared (conflicted copy ")).expect("a conflicted copy");
            let blocks_of = |id: Uuid| {
                let server = server.clone();
                async move {
                    server.call::<Vec<BlockResponse>>("get_document_blocks", json!({ "documentId": id })).await.unwrap()
                }
            };
            assert_eq!(text_of(&blocks_of(shared.id).await), "theirs", "the server's version is kept");
            assert_eq!(text_of(&blocks_of(copy.id).await), "mine, final", "this device's version is the copy");
            let made_blocks = blocks_of(page.id).await;
            assert_eq!(made_blocks[1].content["props"]["url"], format!("notetaker-file:{}", photo.id));
            let (_, _, data) = server.download(photo.id).await.unwrap();
            assert_eq!(data, vec![1, 2, 3], "files made offline keep their ID");

            // The copy now matches the server, conflict copy included.
            let local_shared = block_service::get_document_blocks(&cache, user.id, shared.id).await.unwrap();
            assert_eq!(text_of(&local_shared.into_iter().map(Into::into).collect::<Vec<_>>()), "theirs");
            let local = document_service::list_documents(&cache, user.id, ws).await.unwrap();
            assert_eq!(local.len(), 4);

            // A quiet sync changes nothing (no churn in the window).
            let status = sync::sync_with(&handle, &cache, Ok(server.clone())).await;
            assert!(status.changed_documents.is_empty(), "{:?}", status.changed_documents);

            // A page deleted for good on the server goes from the copy too.
            server.call::<Vec<Uuid>>("archive_document", json!({ "id": other.id })).await.unwrap();
            server.call::<Vec<Uuid>>("delete_document_permanently", json!({ "id": other.id })).await.unwrap();
            let status = sync::sync_with(&handle, &cache, Ok(server.clone())).await;
            assert!(status.changed_documents.contains(&other.id));
            assert!(document_service::get_owned_document(&cache, user.id, other.id).await.is_err());

            // A server file is kept in the copy the first time it's shown.
            let uploaded = server.upload(ws, "s.txt", "text/plain", b"hi".to_vec()).await.unwrap();
            let kept = sync::fetch_file_with(&handle, &cache, user.id, uploaded.id, &server).await.unwrap();
            assert_eq!((kept.file_name.as_str(), kept.data.as_slice()), ("s.txt", b"hi".as_slice()));
            assert!(attachment_service::get_attachment(&cache, user.id, uploaded.id).await.is_ok());
        });
    }
}
