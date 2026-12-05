//! Offline sync for remote spaces (desktop app).
//!
//! The device keeps a copy of a server workspace in a local SQLite database.
//! `changes_since` runs on the server: the pages changed since the device's
//! last sync (with their blocks) and the IDs of every page, so the device
//! notices pages deleted for good. `apply_changes` runs on the device's copy.
//! Rows keep the server's IDs and timestamps.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::api::DocumentResponse;
use crate::entities::{blocks, documents};
use crate::error::AppResult;
use crate::services::search_service;
use crate::services::workspace_service::get_owned_workspace;

/// Pages per query when loading blocks (keeps `IN (…)` lists short).
const CHUNK: usize = 500;

/// Timestamps from different databases differ below a millisecond
/// (nanoseconds in memory, microseconds stored).
pub fn same_time(a: DateTime<Utc>, b: DateTime<Utc>) -> bool {
    (a - b).num_microseconds().is_some_and(|us| us.abs() < 1000)
}

/// A block with the page it belongs to.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBlock {
    pub id: Uuid,
    pub document_id: Uuid,
    pub block_type: String,
    pub content: serde_json::Value,
}

/// What changed in a workspace since a point in time.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncChanges {
    /// The server's time when this was read; the next `since`.
    pub now: DateTime<Utc>,
    /// Pages created or changed (including pages in the trash).
    pub documents: Vec<DocumentResponse>,
    /// The blocks of those pages, in page order.
    pub blocks: Vec<SyncBlock>,
    /// Every page in the workspace; pages missing here were deleted for good.
    pub document_ids: Vec<Uuid>,
}

/// Pages of the workspace changed at or after `since` (all pages without it).
pub async fn changes_since<C: ConnectionTrait>(
    db: &C,
    user_id: Uuid,
    workspace_id: Uuid,
    since: Option<DateTime<Utc>>,
) -> AppResult<SyncChanges> {
    get_owned_workspace(db, user_id, workspace_id).await?;
    let now = Utc::now();

    let mut query = documents::Entity::find().filter(documents::Column::WorkspaceId.eq(workspace_id));
    if let Some(since) = since {
        query = query.filter(documents::Column::UpdatedAt.gte(since));
    }
    let changed = query.order_by_asc(documents::Column::CreatedAt).all(db).await?;

    let mut block_rows = Vec::new();
    let ids: Vec<Uuid> = changed.iter().map(|d| d.id).collect();
    for chunk in ids.chunks(CHUNK) {
        let rows = blocks::Entity::find()
            .filter(blocks::Column::DocumentId.is_in(chunk.to_vec()))
            .order_by_asc(blocks::Column::DocumentId)
            .order_by_asc(blocks::Column::SortOrder)
            .all(db)
            .await?;
        block_rows.extend(rows.into_iter().map(|b| SyncBlock {
            id: b.id,
            document_id: b.document_id,
            block_type: b.block_type,
            content: b.content,
        }));
    }

    let document_ids: Vec<Uuid> = documents::Entity::find()
        .select_only()
        .column(documents::Column::Id)
        .filter(documents::Column::WorkspaceId.eq(workspace_id))
        .into_tuple()
        .all(db)
        .await?;

    Ok(SyncChanges {
        now,
        documents: changed.into_iter().map(Into::into).collect(),
        blocks: block_rows,
        document_ids,
    })
}

/// Apply server changes to the device's copy of workspace `workspace_id`.
/// Pages in `keep` have local changes not sent yet; they are left alone (and
/// not deleted). Returns the pages that changed (including deleted ones).
pub async fn apply_changes<C: TransactionTrait>(
    db: &C,
    workspace_id: Uuid,
    changes: SyncChanges,
    keep: &HashSet<Uuid>,
) -> AppResult<Vec<Uuid>> {
    let txn = db.begin().await?;
    let local: HashMap<Uuid, documents::Model> = documents::Entity::find()
        .filter(documents::Column::WorkspaceId.eq(workspace_id))
        .all(&txn)
        .await?
        .into_iter()
        .map(|d| (d.id, d))
        .collect();

    // Pages that are new or differ from the copy (a sync re-reads a little
    // overlap, so most pages it sees are already up to date).
    let incoming: Vec<DocumentResponse> = changes
        .documents
        .into_iter()
        .filter(|d| !keep.contains(&d.id))
        .filter(|d| local.get(&d.id).is_none_or(|l| !same_time(l.updated_at, d.updated_at)))
        .collect();
    let incoming_ids: HashSet<Uuid> = incoming.iter().map(|d| d.id).collect();

    // Pages deleted for good on the server (pages created here and not sent
    // yet are in `keep`).
    let on_server: HashSet<Uuid> = changes.document_ids.into_iter().collect();
    let gone: Vec<Uuid> = local
        .keys()
        .filter(|id| !on_server.contains(id) && !keep.contains(id))
        .copied()
        .collect();

    // Pages first without their parent, then the parents, so the order of the
    // list doesn't matter for the foreign key.
    for d in &incoming {
        let row = documents::ActiveModel {
            id: Set(d.id),
            title: Set(d.title.clone()),
            workspace_id: Set(workspace_id),
            parent_id: Set(None),
            is_archived: Set(d.is_archived),
            sort_order: Set(d.sort_order),
            created_at: Set(d.created_at),
            updated_at: Set(d.updated_at),
        };
        // `Entity::insert` skips `before_save`, so the server's timestamps stay.
        documents::Entity::insert(row)
            .on_conflict(
                OnConflict::column(documents::Column::Id)
                    .update_columns([
                        documents::Column::Title,
                        documents::Column::ParentId,
                        documents::Column::IsArchived,
                        documents::Column::SortOrder,
                        documents::Column::CreatedAt,
                        documents::Column::UpdatedAt,
                    ])
                    .to_owned(),
            )
            .exec_without_returning(&txn)
            .await?;
    }
    for d in incoming.iter().filter(|d| d.parent_id.is_some()) {
        documents::Entity::update_many()
            .col_expr(documents::Column::ParentId, Expr::value(d.parent_id))
            .filter(documents::Column::Id.eq(d.id))
            .exec(&txn)
            .await?;
    }

    // Their blocks: replaced as a whole.
    let ids: Vec<Uuid> = incoming_ids.iter().copied().collect();
    for chunk in ids.chunks(CHUNK) {
        blocks::Entity::delete_many()
            .filter(blocks::Column::DocumentId.is_in(chunk.to_vec()))
            .exec(&txn)
            .await?;
    }
    let now = Utc::now();
    let mut contents: HashMap<Uuid, Vec<serde_json::Value>> = HashMap::new();
    let mut sort_orders: HashMap<Uuid, i32> = HashMap::new();
    let mut rows = Vec::new();
    for b in changes.blocks.into_iter().filter(|b| incoming_ids.contains(&b.document_id)) {
        let order = sort_orders.entry(b.document_id).or_insert(0);
        contents.entry(b.document_id).or_default().push(b.content.clone());
        rows.push(blocks::ActiveModel {
            id: Set(b.id),
            document_id: Set(b.document_id),
            sort_order: Set(*order),
            block_type: Set(b.block_type),
            content: Set(b.content),
            created_at: Set(now),
            updated_at: Set(now),
        });
        *order += 1;
    }
    let mut rows = rows.into_iter().peekable();
    while rows.peek().is_some() {
        let chunk: Vec<_> = rows.by_ref().take(CHUNK).collect();
        blocks::Entity::insert_many(chunk).exec_without_returning(&txn).await?;
    }
    for d in &incoming {
        let page = contents.remove(&d.id).unwrap_or_default();
        search_service::index_document(&txn, d.id, &d.title, &page).await?;
    }

    // Deleted pages (their blocks and index rows go with them; children that
    // stay lose their parent).
    for chunk in gone.chunks(CHUNK) {
        documents::Entity::delete_many()
            .filter(documents::Column::Id.is_in(chunk.to_vec()))
            .exec(&txn)
            .await?;
    }

    txn.commit().await?;
    Ok(incoming.iter().map(|d| d.id).chain(gone).collect())
}
