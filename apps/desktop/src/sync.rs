//! Offline sync for remote spaces (ROADMAP Phase 6, local-first).
//!
//! A remote space keeps a copy of its server workspace in a local SQLite file
//! (`remote-<space id>.db`, same schema as any space). Every command reads and
//! writes that copy, so the space works the same with or without a network.
//! Each change is also written to `sync_outbox` (same transaction): the
//! server command and its arguments.
//!
//! A background task per open remote space syncs: soon after a change, and
//! every 30 seconds. A sync first sends the outbox in order, then pulls what
//! changed on the server since the last sync (`sync_changes`) into the copy.
//!
//! Conflicts: a page save carries the page's `updated_at` as last seen from the
//! server. If the page changed there since, the server refuses it; the device's
//! version is then saved as a new page "<title> (conflicted copy <time>)" next
//! to it, and the pull brings the server's version. Nothing is overwritten.
//!
//! Files: the copy keeps each server file the first time it's shown; files
//! added here are uploaded with the same ID.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Local, Utc};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, Schema, Set,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use uuid::Uuid;

use note_core::api::DocumentResponse;
use note_core::entities::{attachments, documents, workspaces};
use note_core::error::{AppError, AppResult};
use note_core::services::block_service::BlockInput;
use note_core::services::sync_service::{self, SyncChanges};
use note_core::services::attachment_service;

use crate::remote::RemoteClient;

/// Event sent to the window when a space's sync state changes.
pub const EVENT: &str = "sync-status";

/// Receives the status after every sync.
pub type StatusListener = Arc<dyn Fn(&SyncStatus) + Send + Sync>;
/// Time between syncs while nothing changes here.
const INTERVAL: Duration = Duration::from_secs(30);
/// Wait after a change before syncing, so a burst of edits goes in one round.
const DEBOUNCE: Duration = Duration::from_millis(1500);
/// A pull re-reads this much before the last sync, in case a server write
/// committed late.
const OVERLAP_SECONDS: i64 = 120;

/// Changes waiting to be sent to the server, in order.
pub mod outbox {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "sync_outbox")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        /// The page the change is about (pulls leave such pages alone).
        pub document_id: Option<Uuid>,
        /// The note-server command (`POST /api/<command>`).
        pub command: String,
        pub args: Json,
        /// Bumped when a queued page save is replaced by a newer one.
        pub revision: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

/// Sync bookkeeping: `last_sync`, and `base:<page id>` = the page's
/// `updated_at` as last seen from the server (for conflict checks).
pub mod meta {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "sync_meta")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub key: String,
        pub value: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

/// Where a remote space's copy lives.
pub fn cache_path(data_dir: &std::path::Path, space_id: &str) -> PathBuf {
    data_dir.join(format!("remote-{space_id}.db"))
}

/// Create the sync tables (if missing) and the workspace row with the server's ID.
pub async fn prepare(db: &DatabaseConnection, user_id: Uuid, workspace_id: Uuid, name: &str) -> AppResult<()> {
    let backend = db.get_database_backend();
    let schema = Schema::new(backend);
    for mut table in [schema.create_table_from_entity(outbox::Entity), schema.create_table_from_entity(meta::Entity)] {
        db.execute(backend.build(table.if_not_exists())).await?;
    }
    if workspaces::Entity::find_by_id(workspace_id).one(db).await?.is_none() {
        workspaces::ActiveModel {
            id: Set(workspace_id),
            name: Set(name.to_string()),
            owner_id: Set(user_id),
            ..Default::default()
        }
        .insert(db)
        .await?;
    }
    Ok(())
}

async fn get_meta<C: ConnectionTrait>(db: &C, key: &str) -> AppResult<Option<String>> {
    Ok(meta::Entity::find_by_id(key.to_string()).one(db).await?.map(|m| m.value))
}

async fn set_meta<C: ConnectionTrait>(db: &C, key: &str, value: &str) -> AppResult<()> {
    let row = meta::ActiveModel { key: Set(key.to_string()), value: Set(value.to_string()) };
    meta::Entity::insert(row)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(meta::Column::Key)
                .update_column(meta::Column::Value)
                .to_owned(),
        )
        .exec_without_returning(db)
        .await?;
    Ok(())
}

async fn delete_meta<C: ConnectionTrait>(db: &C, key: &str) -> AppResult<()> {
    meta::Entity::delete_by_id(key.to_string()).exec(db).await?;
    Ok(())
}

/// When the copy was last synced with the server (never: `None`).
pub async fn last_sync<C: ConnectionTrait>(db: &C) -> AppResult<Option<DateTime<Utc>>> {
    Ok(get_meta(db, "last_sync").await?.and_then(|v| v.parse().ok()))
}

/// Number of changes not sent yet.
pub async fn pending<C: ConnectionTrait>(db: &C) -> AppResult<u64> {
    Ok(outbox::Entity::find().count(db).await?)
}

fn base_key(document_id: Uuid) -> String {
    format!("base:{document_id}")
}

/// Record a change for the server, in the same transaction as the change to
/// the copy. A page save replaces a queued save of the same page if nothing
/// else about that page was queued after it.
pub async fn queue<C: ConnectionTrait>(db: &C, document_id: Option<Uuid>, command: &str, args: Value) -> AppResult<()> {
    if command == "save_document_blocks" {
        let last = outbox::Entity::find()
            .filter(outbox::Column::DocumentId.eq(document_id))
            .order_by_desc(outbox::Column::Id)
            .one(db)
            .await?;
        if let Some(last) = last.filter(|e| e.command == command) {
            let revision = last.revision + 1;
            let mut row: outbox::ActiveModel = last.into();
            row.args = Set(args);
            row.revision = Set(revision);
            row.update(db).await?;
            return Ok(());
        }
    }
    outbox::ActiveModel {
        document_id: Set(document_id),
        command: Set(command.to_string()),
        args: Set(args),
        revision: Set(0),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(())
}

/// What the window shows about a remote space's sync.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub space_id: String,
    /// "syncing", "synced", "offline", "signedOut" or "error".
    pub state: &'static str,
    pub last_synced: Option<DateTime<Utc>>,
    /// Changes not sent yet.
    pub pending: u64,
    /// Why the last sync stopped, or a change the server refused.
    pub message: Option<String>,
    /// Pages the last pull changed (the window reloads them).
    pub changed_documents: Vec<Uuid>,
}

/// A remote space's sync: shared by its commands and its background task.
pub struct SyncHandle {
    pub space_id: String,
    pub workspace_id: Uuid,
    url: String,
    /// Held while writing to the copy, so a pull never overwrites a change
    /// that is being made.
    pub write_lock: AsyncMutex<()>,
    /// One sync at a time.
    running: AsyncMutex<()>,
    wake: Notify,
    stopped: AtomicBool,
    status: Mutex<SyncStatus>,
}

impl SyncHandle {
    pub fn new(space_id: &str, workspace_id: Uuid, url: &str) -> Arc<Self> {
        Arc::new(Self {
            space_id: space_id.to_string(),
            workspace_id,
            url: url.to_string(),
            write_lock: AsyncMutex::new(()),
            running: AsyncMutex::new(()),
            wake: Notify::new(),
            stopped: AtomicBool::new(false),
            status: Mutex::new(SyncStatus {
                space_id: space_id.to_string(),
                state: "syncing",
                last_synced: None,
                pending: 0,
                message: None,
                changed_documents: Vec::new(),
            }),
        })
    }

    /// Sync soon (after a change here).
    pub fn changed(&self) {
        self.wake.notify_one();
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    pub fn status(&self) -> SyncStatus {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn client(&self) -> AppResult<RemoteClient> {
        let token = crate::spaces::load_password(&self.space_id)?;
        if token.is_empty() {
            return Err(AppError::Unauthenticated);
        }
        RemoteClient::new(&self.url, token)
    }
}

/// Sync every `INTERVAL`, and soon after each change, until stopped.
pub fn spawn(handle: Arc<SyncHandle>, db: DatabaseConnection, listener: Option<StatusListener>) {
    tauri::async_runtime::spawn(async move {
        loop {
            let status = sync_once(&handle, &db).await;
            if let Some(listener) = &listener {
                listener(&status);
            }
            if handle.stopped.load(Ordering::SeqCst) {
                return;
            }
            tokio::select! {
                _ = tokio::time::sleep(INTERVAL) => {}
                _ = handle.wake.notified() => tokio::time::sleep(DEBOUNCE).await,
            }
            if handle.stopped.load(Ordering::SeqCst) {
                return;
            }
        }
    });
}

/// One sync: send the outbox, then pull. Never fails; the outcome is the status.
pub async fn sync_once(handle: &SyncHandle, db: &DatabaseConnection) -> SyncStatus {
    sync_with(handle, db, handle.client()).await
}

/// `sync_once` with the server connection given (tests pass their own).
pub async fn sync_with(handle: &SyncHandle, db: &DatabaseConnection, client: AppResult<RemoteClient>) -> SyncStatus {
    let _running = handle.running.lock().await;
    let result = async {
        let client = client?;
        let refused = push(handle, db, &client).await?;
        let changed = pull(handle, db, &client).await?;
        AppResult::Ok((refused, changed))
    }
    .await;

    let last_synced = last_sync(db).await.ok().flatten();
    let pending = pending(db).await.unwrap_or(0);
    let (state, message, changed_documents) = match result {
        Ok((refused, changed)) => ("synced", refused, changed),
        Err(AppError::Unreachable(m)) => ("offline", Some(m), Vec::new()),
        Err(AppError::Unauthenticated) => ("signedOut", None, Vec::new()),
        Err(e) => ("error", Some(e.to_string()), Vec::new()),
    };
    let status = SyncStatus {
        space_id: handle.space_id.clone(),
        state,
        last_synced,
        pending,
        message,
        changed_documents,
    };
    *handle.status.lock().unwrap_or_else(|e| e.into_inner()) = status.clone();
    status
}

/// Send queued changes in order. Stops at the first one that can't be sent
/// now (no network, signed out, server error); those stay queued. Changes the
/// server refuses for good are dropped; returns the last such message.
async fn push(handle: &SyncHandle, db: &DatabaseConnection, client: &RemoteClient) -> AppResult<Option<String>> {
    let mut refused = None;
    loop {
        let Some(entry) = outbox::Entity::find().order_by_asc(outbox::Column::Id).one(db).await? else {
            return Ok(refused);
        };
        match send(handle, db, client, &entry).await {
            Ok(()) => {}
            Err(e @ (AppError::Unreachable(_) | AppError::Unauthenticated | AppError::Internal(_) | AppError::Db(_))) => {
                return Err(e);
            }
            // Already gone on the server (deleted there): nothing left to do.
            Err(AppError::NotFound(_)) => {}
            Err(e) => {
                eprintln!("sync: the server refused {} ({}): {e}", entry.command, handle.space_id);
                refused = Some(format!("A change couldn't be synced: {e}"));
            }
        }
        // Done with it, unless it was replaced by a newer save meanwhile.
        let _lock = handle.write_lock.lock().await;
        outbox::Entity::delete_many()
            .filter(outbox::Column::Id.eq(entry.id))
            .filter(outbox::Column::Revision.eq(entry.revision))
            .exec(db)
            .await?;
    }
}

/// Send one queued change and record what the server answered.
async fn send(handle: &SyncHandle, db: &DatabaseConnection, client: &RemoteClient, entry: &outbox::Model) -> AppResult<()> {
    match entry.command.as_str() {
        "save_document_blocks" => {
            let document_id = entry.document_id.ok_or_else(|| AppError::Invalid("Save without a page".into()))?;
            let mut args = entry.args.clone();
            let base = get_meta(db, &base_key(document_id)).await?;
            args["expectedUpdatedAt"] = base.map_or(Value::Null, Value::String);
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Saved {
                updated_at: DateTime<Utc>,
            }
            match client.call::<Saved>("save_document_blocks", args).await {
                Ok(saved) => record_server_time(handle, db, document_id, saved.updated_at).await,
                Err(AppError::Conflict(_)) => save_conflicted_copy(handle, db, client, document_id, entry, true).await,
                Err(AppError::NotFound(_)) => save_conflicted_copy(handle, db, client, document_id, entry, false).await,
                Err(e) => Err(e),
            }
        }
        "upload_attachment" => {
            let id: Uuid = serde_json::from_value(entry.args["id"].clone())
                .map_err(|_| AppError::Invalid("Upload without a file ID".into()))?;
            // Deleted here since: nothing to send.
            let Some(file) = attachments::Entity::find_by_id(id).one(db).await? else {
                return Ok(());
            };
            client
                .upload_with_id(handle.workspace_id, Some(id), &file.file_name, &file.mime_type, file.data)
                .await?;
            Ok(())
        }
        "archive_document" | "delete_document_permanently" => {
            let ids: Vec<Uuid> = client.call(&entry.command, entry.args.clone()).await?;
            // Their server time changed; don't check the next save against it.
            for id in ids {
                delete_meta(db, &base_key(id)).await?;
            }
            Ok(())
        }
        "restore_document" => {
            let docs: Vec<DocumentResponse> = client.call(&entry.command, entry.args.clone()).await?;
            for doc in docs {
                record_server_time(handle, db, doc.id, doc.updated_at).await?;
            }
            Ok(())
        }
        // create_document, update_document_title, move_document
        _ => {
            let doc: DocumentResponse = client.call(&entry.command, entry.args.clone()).await?;
            record_server_time(handle, db, doc.id, doc.updated_at).await
        }
    }
}

/// The page's time on the server after our change: the base for the next
/// conflict check, and the copy's `updated_at` (so the pull sees it's current).
async fn record_server_time(
    handle: &SyncHandle,
    db: &DatabaseConnection,
    document_id: Uuid,
    updated_at: DateTime<Utc>,
) -> AppResult<()> {
    let _lock = handle.write_lock.lock().await;
    set_meta(db, &base_key(document_id), &updated_at.to_rfc3339()).await?;
    let waiting = outbox::Entity::find()
        .filter(outbox::Column::DocumentId.eq(document_id))
        .count(db)
        .await?;
    // Only when this was the page's last queued change; otherwise the copy is newer.
    if waiting <= 1 {
        documents::Entity::update_many()
            .col_expr(documents::Column::UpdatedAt, Expr::value(updated_at))
            .filter(documents::Column::Id.eq(document_id))
            .exec(db)
            .await?;
    }
    Ok(())
}

/// The page changed on the server (or was deleted there) while it was edited
/// here: keep this version as a new page next to it. Queued saves of the page
/// are folded into this one copy; the pull then brings the server's version.
async fn save_conflicted_copy(
    handle: &SyncHandle,
    db: &DatabaseConnection,
    client: &RemoteClient,
    document_id: Uuid,
    entry: &outbox::Model,
    parent_exists: bool,
) -> AppResult<()> {
    // The newest queued content of the page (a later save may be waiting).
    let latest = outbox::Entity::find()
        .filter(outbox::Column::DocumentId.eq(document_id))
        .filter(outbox::Column::Command.eq("save_document_blocks"))
        .order_by_desc(outbox::Column::Id)
        .one(db)
        .await?;
    let args = latest.as_ref().map_or(&entry.args, |l| &l.args);
    let blocks: Vec<BlockInput> = serde_json::from_value(args["blocks"].clone())
        .map_err(|e| AppError::Invalid(format!("Queued page content is unreadable: {e}")))?;

    let local = documents::Entity::find_by_id(document_id).one(db).await?;
    let title = local.as_ref().map_or("Untitled", |d| d.title.as_str());
    let parent_id = if parent_exists { local.as_ref().and_then(|d| d.parent_id) } else { None };
    let when = Local::now().format("%Y-%m-%d %H:%M");
    let copy_title: String = format!("{title} (conflicted copy {when})").chars().take(255).collect();

    let copy: DocumentResponse = client
        .call(
            "create_document",
            json!({ "workspaceId": handle.workspace_id, "title": copy_title, "parentId": parent_id, "id": Uuid::new_v4() }),
        )
        .await?;
    // New block IDs: the originals belong to the other page on the server.
    let blocks: Vec<BlockInput> = blocks.into_iter().map(|b| BlockInput { id: None, ..b }).collect();
    client
        .call::<Value>("save_document_blocks", json!({ "documentId": copy.id, "blocks": blocks }))
        .await?;

    // The page's other queued saves are in the copy now; the pull brings the server's version.
    let _lock = handle.write_lock.lock().await;
    outbox::Entity::delete_many()
        .filter(outbox::Column::DocumentId.eq(document_id))
        .filter(outbox::Column::Command.eq("save_document_blocks"))
        .filter(outbox::Column::Id.ne(entry.id))
        .exec(db)
        .await?;
    delete_meta(db, &base_key(document_id)).await?;
    // Make the pull replace this page with the server's version.
    documents::Entity::update_many()
        .col_expr(documents::Column::UpdatedAt, Expr::value(DateTime::<Utc>::UNIX_EPOCH))
        .filter(documents::Column::Id.eq(document_id))
        .exec(db)
        .await?;
    Ok(())
}

/// Bring the server's changes into the copy. Returns the pages it changed.
async fn pull(handle: &SyncHandle, db: &DatabaseConnection, client: &RemoteClient) -> AppResult<Vec<Uuid>> {
    let since = last_sync(db).await?.map(|t| t - chrono::Duration::seconds(OVERLAP_SECONDS));
    let changes: SyncChanges = client
        .call("sync_changes", json!({ "workspaceId": handle.workspace_id, "since": since }))
        .await?;
    let now = changes.now;

    let _lock = handle.write_lock.lock().await;
    let keep: HashSet<Uuid> = outbox::Entity::find()
        .all(db)
        .await?
        .into_iter()
        .filter_map(|e| e.document_id)
        .collect();
    let bases: Vec<(Uuid, DateTime<Utc>)> = changes
        .documents
        .iter()
        .filter(|d| !keep.contains(&d.id))
        .map(|d| (d.id, d.updated_at))
        .collect();
    let changed = sync_service::apply_changes(db, handle.workspace_id, changes, &keep).await?;
    for (id, updated_at) in bases {
        set_meta(db, &base_key(id), &updated_at.to_rfc3339()).await?;
    }
    set_meta(db, "last_sync", &now.to_rfc3339()).await?;
    Ok(changed)
}

/// A server file for the copy: kept the first time it's shown.
pub async fn fetch_file(
    handle: &SyncHandle,
    db: &DatabaseConnection,
    user_id: Uuid,
    file_id: Uuid,
) -> AppResult<attachments::Model> {
    fetch_file_with(handle, db, user_id, file_id, &handle.client()?).await
}

/// `fetch_file` with the server connection given (tests pass their own).
pub async fn fetch_file_with(
    handle: &SyncHandle,
    db: &DatabaseConnection,
    user_id: Uuid,
    file_id: Uuid,
    client: &RemoteClient,
) -> AppResult<attachments::Model> {
    let (mime_type, disposition, data) = client.download(file_id).await?;
    let name = attachment_service::file_name_from_disposition(&disposition).unwrap_or_else(|| "file".into());
    attachment_service::create_attachment_with_id(db, user_id, handle.workspace_id, Some(file_id), &name, &mime_type, data)
        .await
}
