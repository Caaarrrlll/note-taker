//! Search pages by title and text.
//!
//! Each page's title and plain text are stored lowercased in `search_index`,
//! and a search is a case-insensitive substring match (`LIKE '%term%'` per
//! word, all words required). The same query runs on every backend, partial
//! words match, and nothing depends on a database's full-text settings. It
//! scans the workspace's pages, which is fine at notes scale.
//!
//! Index rows are written when a page is saved or renamed. A search first
//! indexes the workspace's pages that have no row yet (pages from before this
//! existed, copied databases, new empty pages).

use std::collections::HashMap;

use sea_orm::sea_query::{Expr, LikeExpr, OnConflict};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect, RelationTrait,
    Set,
};
use serde_json::Value;
use uuid::Uuid;

use crate::entities::{blocks, documents, search_index};
use crate::error::AppResult;
use crate::services::workspace_service::get_owned_workspace;

/// Most results returned (best first).
pub const MAX_RESULTS: usize = 30;
/// Words used from a query; more are ignored.
const MAX_TERMS: usize = 8;
/// Characters of context shown around a match.
const SNIPPET_BEFORE: usize = 50;
const SNIPPET_LENGTH: usize = 160;

/// One page found, with a bit of its text around the first match.
pub struct SearchHit {
    pub document: documents::Model,
    pub snippet: String,
}

/// Append a block's plain text: text runs, captions, file names, table cells
/// and nested blocks (one line per block). Links, colours and other props are left out.
pub fn block_text(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            for (key, v) in map {
                match (key.as_str(), v) {
                    ("text", Value::String(text)) => out.push_str(text),
                    ("caption" | "name", Value::String(text)) if !text.is_empty() => {
                        out.push_str(text);
                        out.push(' ');
                    }
                    _ => block_text(v, out),
                }
            }
            // A block or table cell ends a line; inline text runs don't.
            let kind = map.get("type").and_then(Value::as_str);
            if kind.is_some_and(|k| k != "text" && k != "link") {
                out.push('\n');
            }
        }
        Value::Array(items) => items.iter().for_each(|v| block_text(v, out)),
        _ => {}
    }
}

/// Lowercased (title, text) for a page's index row.
fn index_row(document_id: Uuid, title: &str, contents: &[Value]) -> search_index::ActiveModel {
    let mut body = String::new();
    contents.iter().for_each(|c| block_text(c, &mut body));
    search_index::ActiveModel {
        document_id: Set(document_id),
        title: Set(lower_title(title)),
        body: Set(body.to_lowercase()),
    }
}

/// Lowercased, and at most 255 characters (the column's length).
fn lower_title(title: &str) -> String {
    title.to_lowercase().chars().take(255).collect()
}

/// Write a page's index row (after its content changed).
pub async fn index_document<C: ConnectionTrait>(
    db: &C,
    document_id: Uuid,
    title: &str,
    contents: &[Value],
) -> AppResult<()> {
    search_index::Entity::delete_by_id(document_id).exec(db).await?;
    search_index::Entity::insert(index_row(document_id, title, contents))
        .exec_without_returning(db)
        .await?;
    Ok(())
}

/// Update the title in a page's index row (if it has one yet).
pub async fn index_title<C: ConnectionTrait>(db: &C, document_id: Uuid, title: &str) -> AppResult<()> {
    search_index::Entity::update_many()
        .col_expr(search_index::Column::Title, Expr::value(lower_title(title)))
        .filter(search_index::Column::DocumentId.eq(document_id))
        .exec(db)
        .await?;
    Ok(())
}

/// Index the workspace's pages that have no index row yet.
async fn index_missing<C: ConnectionTrait>(db: &C, workspace_id: Uuid) -> AppResult<()> {
    let missing: Vec<documents::Model> = documents::Entity::find()
        .join(JoinType::LeftJoin, search_index::Relation::Document.def().rev())
        .filter(documents::Column::WorkspaceId.eq(workspace_id))
        .filter(search_index::Column::DocumentId.is_null())
        .all(db)
        .await?;
    for doc in missing {
        let contents: Vec<Value> = blocks::Entity::find()
            .select_only()
            .column(blocks::Column::Content)
            .filter(blocks::Column::DocumentId.eq(doc.id))
            .order_by_asc(blocks::Column::SortOrder)
            .into_tuple()
            .all(db)
            .await?;
        // Another search may index the same page at the same moment.
        search_index::Entity::insert(index_row(doc.id, &doc.title, &contents))
            .on_conflict(OnConflict::column(search_index::Column::DocumentId).do_nothing().to_owned())
            .exec_without_returning(db)
            .await?;
    }
    Ok(())
}

/// `%term%` for `LIKE`, with `!` escaping `%`, `_` and itself (a backslash
/// would need different quoting per backend).
fn contains(term: &str) -> LikeExpr {
    let escaped: String = term
        .chars()
        .flat_map(|c| match c {
            '%' | '_' | '!' => vec!['!', c],
            _ => vec![c],
        })
        .collect();
    LikeExpr::new(format!("%{escaped}%")).escape('!')
}

/// Pages (not in the trash) whose title or text contains every word of
/// `query`, case-insensitively. Pages matching in the title come first, then
/// the most recently changed.
pub async fn search_documents<C: ConnectionTrait>(
    db: &C,
    user_id: Uuid,
    workspace_id: Uuid,
    query: &str,
) -> AppResult<Vec<SearchHit>> {
    get_owned_workspace(db, user_id, workspace_id).await?;
    let query = query.to_lowercase();
    let mut terms: Vec<&str> = Vec::new();
    for term in query.split_whitespace() {
        if !terms.contains(&term) && terms.len() < MAX_TERMS {
            terms.push(term);
        }
    }
    if terms.is_empty() {
        return Ok(Vec::new());
    }

    index_missing(db, workspace_id).await?;

    let mut select = documents::Entity::find()
        .join(JoinType::InnerJoin, search_index::Relation::Document.def().rev())
        .filter(documents::Column::WorkspaceId.eq(workspace_id))
        .filter(documents::Column::IsArchived.eq(false));
    for term in &terms {
        select = select.filter(
            Condition::any()
                .add(Expr::col((search_index::Entity, search_index::Column::Title)).like(contains(term)))
                .add(Expr::col((search_index::Entity, search_index::Column::Body)).like(contains(term))),
        );
    }
    let mut found = select
        .order_by_desc(documents::Column::UpdatedAt)
        .limit(200)
        .all(db)
        .await?;

    // Title matches first; the sort is stable, so each group stays newest first.
    let in_title = |doc: &documents::Model| {
        let title = doc.title.to_lowercase();
        terms.iter().all(|t| title.contains(t))
    };
    found.sort_by_key(|doc| !in_title(doc));
    found.truncate(MAX_RESULTS);

    // Snippets from the original (not lowercased) text.
    let ids: Vec<Uuid> = found.iter().map(|d| d.id).collect();
    let mut texts: HashMap<Uuid, String> = HashMap::new();
    if !ids.is_empty() {
        let rows: Vec<(Uuid, Value)> = blocks::Entity::find()
            .select_only()
            .column(blocks::Column::DocumentId)
            .column(blocks::Column::Content)
            .filter(blocks::Column::DocumentId.is_in(ids))
            .order_by_asc(blocks::Column::DocumentId)
            .order_by_asc(blocks::Column::SortOrder)
            .into_tuple()
            .all(db)
            .await?;
        for (id, content) in rows {
            block_text(&content, texts.entry(id).or_default());
        }
    }

    Ok(found
        .into_iter()
        .map(|document| {
            let snippet = snippet(texts.get(&document.id).map(String::as_str).unwrap_or(""), &terms);
            SearchHit { document, snippet }
        })
        .collect())
}

/// About `SNIPPET_LENGTH` characters of `text` around the first matching
/// word (or from the start), on one line, with "…" where it was cut.
pub fn snippet(text: &str, terms: &[&str]) -> String {
    let chars: Vec<char> = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    // Lowercase per character, remembering where each lowercased char came from.
    let mut lower = String::new();
    let mut origin = Vec::new();
    for (i, c) in chars.iter().enumerate() {
        for l in c.to_lowercase() {
            lower.push(l);
            origin.extend(std::iter::repeat_n(i, l.len_utf8()));
        }
    }
    let first = terms.iter().filter_map(|t| lower.find(t)).min().map(|byte| origin[byte]).unwrap_or(0);

    let start = first.saturating_sub(SNIPPET_BEFORE);
    let end = (start + SNIPPET_LENGTH).min(chars.len());
    let mut out: String = chars[start..end].iter().collect();
    out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if start > 0 {
        out.insert(0, '…');
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}
