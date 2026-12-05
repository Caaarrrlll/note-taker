//! Copy a whole notes database to another one (SQLite, PostgreSQL or
//! MariaDB/MySQL, in any direction): users, workspaces, pages, blocks and
//! files (attachments), with their IDs and timestamps unchanged.
//!
//! The target must be empty (freshly migrated). Everything is written in one
//! transaction, then the row counts are compared; on any error nothing is kept
//! in the target. The source is only read. Web sign-in sessions aren't copied.

use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, IntoActiveModel,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, TransactionTrait,
};
use uuid::Uuid;
use serde::Serialize;

use crate::entities::{attachments, blocks, documents, users, workspaces};
use crate::error::{AppError, AppResult};

/// Rows per INSERT: keeps every statement under SQLite's bound-parameter limit.
const BATCH: usize = 300;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub users: u64,
    pub workspaces: u64,
    pub documents: u64,
    pub blocks: u64,
    pub attachments: u64,
}

impl Counts {
    pub fn is_empty(&self) -> bool {
        *self == Counts::default()
    }
}

pub async fn count<C: ConnectionTrait>(db: &C) -> AppResult<Counts> {
    Ok(Counts {
        users: users::Entity::find().count(db).await?,
        workspaces: workspaces::Entity::find().count(db).await?,
        documents: documents::Entity::find().count(db).await?,
        blocks: blocks::Entity::find().count(db).await?,
        attachments: attachments::Entity::find().count(db).await?,
    })
}

/// Insert models in batches, keeping every column (ids, timestamps) as is.
/// `insert_many` skips `before_save`, so timestamps aren't touched.
async fn insert_all<C, E, M, A>(db: &C, models: Vec<M>) -> AppResult<()>
where
    C: ConnectionTrait,
    E: EntityTrait<Model = M, ActiveModel = A>,
    M: IntoActiveModel<A>,
    A: ActiveModelTrait<Entity = E> + Send,
{
    let mut rows = models.into_iter().map(|m| m.into_active_model().reset_all()).peekable();
    while rows.peek().is_some() {
        let batch: Vec<A> = rows.by_ref().take(BATCH).collect();
        E::insert_many(batch).exec_without_returning(db).await?;
    }
    Ok(())
}

/// Copy everything from `source` into the empty `target`. Returns the copied
/// row counts (identical in both databases when this succeeds).
pub async fn copy_all(source: &DatabaseConnection, target: &DatabaseConnection) -> AppResult<Counts> {
    let target_counts = count(target).await?;
    if !target_counts.is_empty() {
        return Err(AppError::Invalid(
            "The target database already contains notes. Choose an empty or new database.".into(),
        ));
    }
    let expected = count(source).await?;

    let all_users = users::Entity::find().all(source).await?;
    let all_workspaces = workspaces::Entity::find().all(source).await?;
    let all_documents = documents::Entity::find().order_by_asc(documents::Column::CreatedAt).all(source).await?;
    let all_blocks = blocks::Entity::find().all(source).await?;

    // Pages first without parents, then the parent links, so a child never
    // points at a page that isn't there yet.
    let parents: Vec<_> = all_documents
        .iter()
        .filter_map(|d| d.parent_id.map(|p| (d.id, p)))
        .collect();
    let orphaned: Vec<documents::Model> = all_documents
        .into_iter()
        .map(|d| documents::Model { parent_id: None, ..d })
        .collect();

    let txn = target.begin().await?;
    insert_all(&txn, all_users).await?;
    insert_all(&txn, all_workspaces).await?;
    insert_all(&txn, orphaned).await?;
    for (id, parent_id) in parents {
        documents::Entity::update_many()
            .col_expr(documents::Column::ParentId, sea_orm::sea_query::Expr::value(parent_id))
            .filter(documents::Column::Id.eq(id))
            .exec(&txn)
            .await?;
    }
    insert_all(&txn, all_blocks).await?;

    // Files one at a time: each can be megabytes, so neither batch them nor
    // hold them all in memory.
    let attachment_ids: Vec<Uuid> = attachments::Entity::find()
        .select_only()
        .column(attachments::Column::Id)
        .into_tuple()
        .all(source)
        .await?;
    for id in attachment_ids {
        if let Some(file) = attachments::Entity::find_by_id(id).one(source).await? {
            insert_all(&txn, vec![file]).await?;
        }
    }

    let copied = count(&txn).await?;
    if copied != expected {
        // Dropping the transaction rolls everything back.
        return Err(AppError::Internal(format!(
            "The copy didn't match the original (source {expected:?}, copy {copied:?}); nothing was kept."
        )));
    }
    txn.commit().await?;
    Ok(copied)
}
