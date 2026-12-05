//! Service-level integration tests.
//!
//! By default they run against a fresh in-memory SQLite database per test.
//! Set `TEST_DATABASE_URL` to run them against an existing PostgreSQL or
//! MySQL/MariaDB server (use a throwaway database: tests create rows and
//! never clean up). Tests only use random UUIDs, so they can share one
//! server database and run in parallel.

use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, ModelTrait, Set};
use serde_json::json;
use uuid::Uuid;

use super::attachment_service::*;
use super::auth_service::*;
use super::block_service::*;
use super::document_service::*;
use super::session_service::*;
use super::workspace_service::*;
use crate::db::{self, DbConfig};
use crate::entities::{attachments, blocks, documents, users, workspaces};
use crate::error::AppError;

/// Serialises migrations when several tests hit the same server database at once.
static MIGRATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn is_shared_server_db() -> bool {
    std::env::var("TEST_DATABASE_URL").is_ok()
}

async fn test_db() -> DatabaseConnection {
    let url = std::env::var("TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into());
    let _guard = MIGRATE_LOCK.lock().await;
    db::connect(&DbConfig { url, max_connections: Some(2) })
        .await
        .expect("connect to test database")
}

async fn seed_user(db: &DatabaseConnection) -> users::Model {
    let id = Uuid::new_v4();
    users::ActiveModel {
        id: Set(id),
        email: Set(format!("{id}@test.local")),
        display_name: Set("Test User".into()),
        password_hash: Set(None),
        is_local: Set(false),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("insert user")
}

/// A user with a workspace: (user_id, workspace).
async fn seed_workspace(db: &DatabaseConnection) -> (Uuid, workspaces::Model) {
    let user = seed_user(db).await;
    let ws = create_workspace(db, user.id, "Test Workspace").await.expect("create workspace");
    (user.id, ws)
}

fn block(id: Option<&str>, kind: &str, text: &str) -> BlockInput {
    BlockInput {
        id: id.map(String::from),
        block_type: kind.into(),
        content: json!({ "type": kind, "content": [{ "type": "text", "text": text }] }),
    }
}

// ---------------------------------------------------------------- auth / users

#[tokio::test]
async fn local_user_and_default_workspace_are_created_once() {
    let db = test_db().await;
    let a = ensure_local_user(&db).await.unwrap();
    let b = ensure_local_user(&db).await.unwrap();
    assert_eq!(a.id, b.id);
    assert!(a.is_local && a.password_hash.is_none());

    let ws1 = ensure_default_workspace(&db, a.id).await.unwrap();
    let ws2 = ensure_default_workspace(&db, a.id).await.unwrap();
    assert_eq!(ws1.id, ws2.id);
    assert_eq!(ws1.name, DEFAULT_WORKSPACE_NAME);
    if !is_shared_server_db() {
        assert_eq!(list_user_workspaces(&db, a.id).await.unwrap().len(), 1);
    }
}

#[test]
fn password_hash_round_trip() {
    let hash = hash_password("correct horse battery").unwrap();
    assert!(hash.starts_with("$argon2"));
    assert!(verify_password("correct horse battery", &hash));
    assert!(!verify_password("wrong", &hash));
    assert!(!verify_password("anything", "not-a-hash"));
}

#[tokio::test]
async fn register_and_login() {
    let db = test_db().await;
    let email = format!("{}@Example.com", Uuid::new_v4());

    let user = register(&db, &format!("  {email} "), "Alice", "s3cret-pass").await.unwrap();
    assert_eq!(user.email, email.to_lowercase(), "email is trimmed and lowercased");
    assert!(!user.is_local);

    let logged_in = login(&db, &email.to_uppercase(), "s3cret-pass").await.unwrap();
    assert_eq!(logged_in.id, user.id);

    assert!(matches!(login(&db, &email, "wrong-pass").await, Err(AppError::InvalidCredentials)));
    assert!(matches!(login(&db, "nobody@example.com", "s3cret-pass").await, Err(AppError::InvalidCredentials)));
    assert!(matches!(register(&db, &email, "Again", "s3cret-pass").await, Err(AppError::Invalid(_))));
    assert!(matches!(register(&db, "bad-email", "Bob", "s3cret-pass").await, Err(AppError::Invalid(_))));
    assert!(matches!(register(&db, "b@example.com", "Bob", "short").await, Err(AppError::Invalid(_))));
}

#[tokio::test]
async fn concurrent_first_run_creates_one_local_user() {
    let db = test_db().await;
    let (a, b, c, d) = tokio::join!(
        ensure_local_user(&db),
        ensure_local_user(&db),
        ensure_local_user(&db),
        ensure_local_user(&db),
    );
    let ids: Vec<Uuid> = [a, b, c, d].into_iter().map(|r| r.expect("ensure_local_user").id).collect();
    assert!(ids.iter().all(|id| *id == ids[0]), "all callers get the same local user");
}

#[tokio::test]
async fn sessions_resolve_expire_and_log_out() {
    let db = test_db().await;
    let user = seed_user(&db).await;

    let token = create_session(&db, user.id, chrono::Duration::days(1)).await.unwrap();
    assert_eq!(token.len(), 64, "32 random bytes as hex");
    assert_eq!(user_for_token(&db, &token).await.unwrap(), Some(user.id));
    assert_eq!(user_for_token(&db, "not-a-token").await.unwrap(), None);

    // The raw token is never stored, only its hash.
    let stored = crate::entities::sessions::Entity::find().all(&db).await.unwrap();
    assert!(stored.iter().all(|s| s.token_hash != token));

    delete_session(&db, &token).await.unwrap();
    assert_eq!(user_for_token(&db, &token).await.unwrap(), None, "logged out");

    let expired = create_session(&db, user.id, chrono::Duration::seconds(-1)).await.unwrap();
    assert_eq!(user_for_token(&db, &expired).await.unwrap(), None, "expired sessions don't count");
}

#[tokio::test]
async fn device_tokens_sign_in_list_and_revoke() {
    let db = test_db().await;
    let user = seed_user(&db).await;
    let other = seed_user(&db).await;

    let laptop = create_device_token(&db, user.id, "Work laptop").await.unwrap();
    let pc = create_device_token(&db, user.id, "  ").await.unwrap();
    assert_ne!(laptop, pc);
    assert_eq!(user_for_device_token(&db, &laptop).await.unwrap(), Some(user.id));
    assert_eq!(user_for_device_token(&db, "forged").await.unwrap(), None);

    let devices = list_devices(&db, user.id).await.unwrap();
    assert_eq!(devices.len(), 2);
    assert!(devices.iter().any(|d| d.name == "Desktop app"), "blank names get a default");
    assert!(devices.iter().all(|d| d.token_hash != laptop), "only hashes are stored");

    let laptop_id = devices.iter().find(|d| d.name == "Work laptop").unwrap().id;
    assert!(matches!(revoke_device(&db, other.id, laptop_id).await, Err(AppError::NotFound(_))), "not yours");
    revoke_device(&db, user.id, laptop_id).await.unwrap();
    assert_eq!(user_for_device_token(&db, &laptop).await.unwrap(), None, "revoked");
    assert_eq!(user_for_device_token(&db, &pc).await.unwrap(), Some(user.id), "others keep working");

    delete_device_token(&db, &pc).await.unwrap();
    assert!(list_devices(&db, user.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn has_accounts_ignores_the_local_user() {
    let db = test_db().await;
    ensure_local_user(&db).await.unwrap();
    if !is_shared_server_db() {
        assert!(!has_accounts(&db).await.unwrap());
    }
    register(&db, &format!("{}@example.com", Uuid::new_v4()), "Alice", "s3cret-pass").await.unwrap();
    assert!(has_accounts(&db).await.unwrap());
}

#[tokio::test]
async fn local_user_cannot_log_in_with_a_password() {
    let db = test_db().await;
    ensure_local_user(&db).await.unwrap();
    assert!(matches!(login(&db, LOCAL_USER_EMAIL, "").await, Err(AppError::InvalidCredentials)));
}

// ------------------------------------------------------------------ workspaces

#[tokio::test]
async fn workspaces_are_scoped_to_their_owner() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let (other, _) = seed_workspace(&db).await;

    let listed = list_user_workspaces(&db, user).await.unwrap();
    assert_eq!(listed.iter().map(|w| w.id).collect::<Vec<_>>(), vec![ws.id]);
    assert!(get_owned_workspace(&db, user, ws.id).await.is_ok());
    assert!(matches!(get_owned_workspace(&db, other, ws.id).await, Err(AppError::NotFound(_))));
    assert!(matches!(create_workspace(&db, user, "   ").await, Err(AppError::Invalid(_))));
}

#[tokio::test]
async fn workspaces_rename_and_delete() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let (other, _) = seed_workspace(&db).await;

    let renamed = rename_workspace(&db, user, ws.id, "  School ").await.unwrap();
    assert_eq!(renamed.name, "School");
    assert!(matches!(rename_workspace(&db, user, ws.id, " ").await, Err(AppError::Invalid(_))));
    assert!(matches!(rename_workspace(&db, other, ws.id, "Mine").await, Err(AppError::NotFound(_))));

    // The only workspace stays.
    assert!(matches!(delete_workspace(&db, user, ws.id).await, Err(AppError::Invalid(_))));

    let second = create_workspace(&db, user, "Work").await.unwrap();
    let root = create_document(&db, user, second.id, "Root", None).await.unwrap();
    let child = create_document(&db, user, second.id, "Child", Some(root.id)).await.unwrap();
    save_document_blocks(&db, user, child.id, vec![block(None, "paragraph", "x")]).await.unwrap();
    archive_document(&db, user, root.id).await.unwrap();

    assert!(matches!(delete_workspace(&db, other, second.id).await, Err(AppError::NotFound(_))));
    delete_workspace(&db, user, second.id).await.unwrap();
    assert_eq!(list_user_workspaces(&db, user).await.unwrap().len(), 1);
    assert!(documents::Entity::find_by_id(child.id).one(&db).await.unwrap().is_none());
}

// ------------------------------------------------------------------- documents

#[tokio::test]
async fn documents_crud_and_nesting() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;

    let root = create_document(&db, user, ws.id, "Root", None).await.unwrap();
    let child = create_document(&db, user, ws.id, "Child", Some(root.id)).await.unwrap();
    assert_eq!(child.parent_id, Some(root.id));

    let blank = create_document(&db, user, ws.id, "   ", None).await.unwrap();
    assert_eq!(blank.title, "", "blank titles are trimmed to empty");

    assert_eq!(get_owned_document(&db, user, root.id).await.unwrap().title, "Root");
    assert!(matches!(get_owned_document(&db, user, Uuid::new_v4()).await, Err(AppError::NotFound(_))));
    assert_eq!(list_documents(&db, user, ws.id).await.unwrap().len(), 3);

    let renamed = update_document_title(&db, user, root.id, "Renamed").await.unwrap();
    assert_eq!(renamed.title, "Renamed");
    assert!(matches!(
        update_document_title(&db, user, root.id, &"x".repeat(256)).await,
        Err(AppError::Invalid(_))
    ));
}

#[tokio::test]
async fn other_users_documents_are_invisible() {
    let db = test_db().await;
    let (owner, ws) = seed_workspace(&db).await;
    let (intruder, intruder_ws) = seed_workspace(&db).await;
    let doc = create_document(&db, owner, ws.id, "Private", None).await.unwrap();

    assert!(matches!(get_owned_document(&db, intruder, doc.id).await, Err(AppError::NotFound(_))));
    assert!(matches!(list_documents(&db, intruder, ws.id).await, Err(AppError::NotFound(_))));
    assert!(update_document_title(&db, intruder, doc.id, "Hacked").await.is_err());
    assert!(archive_document(&db, intruder, doc.id).await.is_err());
    assert!(get_document_blocks(&db, intruder, doc.id).await.is_err());
    assert!(save_document_blocks(&db, intruder, doc.id, vec![]).await.is_err());
    // Can't nest your page under someone else's.
    assert!(create_document(&db, intruder, intruder_ws.id, "Sneaky", Some(doc.id)).await.is_err());
}

#[tokio::test]
async fn archiving_a_page_archives_its_descendants() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let a = create_document(&db, user, ws.id, "A", None).await.unwrap();
    let b = create_document(&db, user, ws.id, "B", Some(a.id)).await.unwrap();
    let c = create_document(&db, user, ws.id, "C", Some(b.id)).await.unwrap();
    let other = create_document(&db, user, ws.id, "Other", None).await.unwrap();

    let mut archived = archive_document(&db, user, a.id).await.unwrap();
    archived.sort();
    let mut expected = vec![a.id, b.id, c.id];
    expected.sort();
    assert_eq!(archived, expected);

    let remaining = list_documents(&db, user, ws.id).await.unwrap();
    assert_eq!(remaining.iter().map(|d| d.id).collect::<Vec<_>>(), vec![other.id]);
}

#[tokio::test]
async fn trash_lists_restores_and_permanently_deletes() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let a = create_document(&db, user, ws.id, "A", None).await.unwrap();
    let b = create_document(&db, user, ws.id, "B", Some(a.id)).await.unwrap();
    let c = create_document(&db, user, ws.id, "C", Some(b.id)).await.unwrap();
    save_document_blocks(&db, user, c.id, vec![block(None, "paragraph", "deep content")]).await.unwrap();
    let c_block = get_document_blocks(&db, user, c.id).await.unwrap()[0].id;

    archive_document(&db, user, a.id).await.unwrap();
    let trash: Vec<Uuid> = list_archived_documents(&db, user, ws.id).await.unwrap().iter().map(|d| d.id).collect();
    assert_eq!(trash.len(), 3);
    assert!(trash.contains(&a.id) && trash.contains(&b.id) && trash.contains(&c.id));

    // Restoring B while its parent A is still in the trash: B (and C) come back at the top level.
    let restored = restore_document(&db, user, b.id).await.unwrap();
    let mut restored_ids: Vec<Uuid> = restored.iter().map(|d| d.id).collect();
    restored_ids.sort();
    let mut expected = vec![b.id, c.id];
    expected.sort();
    assert_eq!(restored_ids, expected);
    let b_now = get_owned_document(&db, user, b.id).await.unwrap();
    assert_eq!(b_now.parent_id, None, "restored to top level because its parent is in the trash");
    assert!(!b_now.is_archived);
    assert_eq!(get_owned_document(&db, user, c.id).await.unwrap().parent_id, Some(b.id), "C stays under B");
    assert_eq!(get_document_blocks(&db, user, c.id).await.unwrap().len(), 1, "content survives the trash");

    // Only trashed pages can be deleted permanently.
    assert!(matches!(delete_document_permanently(&db, user, b.id).await, Err(AppError::Invalid(_))));

    // Re-trash B (with C), then delete it for good: pages and their blocks are gone.
    archive_document(&db, user, b.id).await.unwrap();
    let mut deleted = delete_document_permanently(&db, user, b.id).await.unwrap();
    deleted.sort();
    assert_eq!(deleted, expected);
    assert!(documents::Entity::find_by_id(b.id).one(&db).await.unwrap().is_none());
    assert!(documents::Entity::find_by_id(c.id).one(&db).await.unwrap().is_none());
    assert!(blocks::Entity::find_by_id(c_block).one(&db).await.unwrap().is_none());

    // A is still in the trash and restores normally.
    assert_eq!(list_archived_documents(&db, user, ws.id).await.unwrap().len(), 1);
    restore_document(&db, user, a.id).await.unwrap();
    assert!(list_archived_documents(&db, user, ws.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn trash_is_scoped_to_the_owner() {
    let db = test_db().await;
    let (owner, ws) = seed_workspace(&db).await;
    let (intruder, _) = seed_workspace(&db).await;
    let doc = create_document(&db, owner, ws.id, "Private", None).await.unwrap();
    archive_document(&db, owner, doc.id).await.unwrap();

    assert!(list_archived_documents(&db, intruder, ws.id).await.is_err());
    assert!(restore_document(&db, intruder, doc.id).await.is_err());
    assert!(delete_document_permanently(&db, intruder, doc.id).await.is_err());
    assert!(get_owned_document(&db, owner, doc.id).await.unwrap().is_archived);
}

#[tokio::test]
async fn moving_pages_and_cycle_protection() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let a = create_document(&db, user, ws.id, "A", None).await.unwrap();
    let b = create_document(&db, user, ws.id, "B", Some(a.id)).await.unwrap();
    let c = create_document(&db, user, ws.id, "C", Some(b.id)).await.unwrap();

    // Into itself or into its own descendant: rejected.
    assert!(matches!(move_document(&db, user, a.id, Some(a.id), None).await, Err(AppError::Invalid(_))));
    assert!(matches!(move_document(&db, user, a.id, Some(c.id), None).await, Err(AppError::Invalid(_))));

    // To top level, then under a sibling: allowed.
    assert_eq!(move_document(&db, user, c.id, None, None).await.unwrap().parent_id, None);
    assert_eq!(move_document(&db, user, a.id, Some(c.id), None).await.unwrap().parent_id, Some(c.id));

    // Across workspaces: rejected.
    let ws2 = create_workspace(&db, user, "Second").await.unwrap();
    let elsewhere = create_document(&db, user, ws2.id, "Elsewhere", None).await.unwrap();
    assert!(matches!(move_document(&db, user, b.id, Some(elsewhere.id), None).await, Err(AppError::Invalid(_))));
}

#[tokio::test]
async fn pages_keep_a_manual_order() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let titles = |docs: Vec<documents::Model>, parent: Option<Uuid>| {
        docs.into_iter().filter(|d| d.parent_id == parent).map(|d| d.title).collect::<Vec<_>>()
    };

    let a = create_document(&db, user, ws.id, "A", None).await.unwrap();
    let b = create_document(&db, user, ws.id, "B", None).await.unwrap();
    let c = create_document(&db, user, ws.id, "C", None).await.unwrap();
    assert_eq!((a.sort_order, b.sort_order, c.sort_order), (0, 1, 2), "new pages go last");

    // C to the front, then A to the end (None = last).
    move_document(&db, user, c.id, None, Some(0)).await.unwrap();
    assert_eq!(titles(list_documents(&db, user, ws.id).await.unwrap(), None), ["C", "A", "B"]);
    move_document(&db, user, a.id, None, None).await.unwrap();
    assert_eq!(titles(list_documents(&db, user, ws.id).await.unwrap(), None), ["C", "B", "A"]);

    // Into another page at a position; a position past the end means last.
    let x = create_document(&db, user, ws.id, "X", Some(c.id)).await.unwrap();
    move_document(&db, user, a.id, Some(c.id), Some(0)).await.unwrap();
    move_document(&db, user, b.id, Some(c.id), Some(99)).await.unwrap();
    let all = list_documents(&db, user, ws.id).await.unwrap();
    assert_eq!(titles(all.clone(), Some(c.id)), ["A", "X", "B"]);
    assert_eq!(titles(all, None), ["C"]);
    assert_eq!(get_owned_document(&db, user, x.id).await.unwrap().sort_order, 1);

    // A new child goes after the existing ones.
    create_document(&db, user, ws.id, "Y", Some(c.id)).await.unwrap();
    assert_eq!(titles(list_documents(&db, user, ws.id).await.unwrap(), Some(c.id)), ["A", "X", "B", "Y"]);
}

#[tokio::test]
async fn timestamps_are_set_on_insert_and_bumped_on_update() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;

    let before = chrono::Utc::now() - chrono::Duration::seconds(5);
    let doc = create_document(&db, user, ws.id, "Old title", None).await.unwrap();
    assert!(doc.created_at >= before, "created_at should be set to now");
    assert!(doc.updated_at >= doc.created_at);

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;

    let updated = update_document_title(&db, user, doc.id, "New title").await.unwrap();
    assert_eq!(updated.created_at, doc.created_at, "created_at must not change");
    assert!(updated.updated_at > doc.updated_at, "updated_at must move forward");
}

// ---------------------------------------------------------------------- blocks

#[tokio::test]
async fn saving_blocks_inserts_updates_reorders_and_deletes() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let doc = create_document(&db, user, ws.id, "Page", None).await.unwrap();
    let (id1, id2, id3) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string(), Uuid::new_v4().to_string());

    save_document_blocks(&db, user, doc.id, vec![
        block(Some(&id1), "heading", "Title ✓ ünïcödé"),
        block(Some(&id2), "paragraph", "First"),
        block(Some(&id3), "paragraph", "Second"),
    ])
    .await
    .unwrap();

    let saved = get_document_blocks(&db, user, doc.id).await.unwrap();
    assert_eq!(saved.iter().map(|b| b.id.to_string()).collect::<Vec<_>>(), vec![id1.clone(), id2.clone(), id3.clone()]);
    assert_eq!(saved[0].content, block(None, "heading", "Title ✓ ünïcödé").content);
    let created_at_of_1 = saved[0].created_at;

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;

    // Reorder, edit one, delete one, add one.
    let id4 = Uuid::new_v4().to_string();
    save_document_blocks(&db, user, doc.id, vec![
        block(Some(&id3), "paragraph", "Second (edited)"),
        block(Some(&id1), "heading", "Title ✓ ünïcödé"),
        block(Some(&id4), "bulletListItem", "New"),
    ])
    .await
    .unwrap();

    let saved = get_document_blocks(&db, user, doc.id).await.unwrap();
    assert_eq!(saved.iter().map(|b| b.id.to_string()).collect::<Vec<_>>(), vec![id3, id1, id4]);
    assert_eq!(saved[0].content, block(None, "paragraph", "Second (edited)").content);
    assert_eq!(saved[1].created_at, created_at_of_1, "existing blocks keep created_at");
    assert_eq!(saved[2].block_type, "bulletListItem");

    // Saving an empty page clears it, and the page's updated_at moves forward.
    save_document_blocks(&db, user, doc.id, vec![]).await.unwrap();
    assert!(get_document_blocks(&db, user, doc.id).await.unwrap().is_empty());
    let doc_after = get_owned_document(&db, user, doc.id).await.unwrap();
    assert!(doc_after.updated_at > doc.updated_at);
}

#[tokio::test]
async fn saving_blocks_handles_bad_duplicate_and_foreign_ids() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let page1 = create_document(&db, user, ws.id, "One", None).await.unwrap();
    let page2 = create_document(&db, user, ws.id, "Two", None).await.unwrap();

    let shared = Uuid::new_v4().to_string();
    save_document_blocks(&db, user, page1.id, vec![block(Some(&shared), "paragraph", "On page 1")])
        .await
        .unwrap();

    // Same ID as a block on page 1, a duplicate within the save, a non-UUID ID and no ID.
    let dup = Uuid::new_v4().to_string();
    save_document_blocks(&db, user, page2.id, vec![
        block(Some(&shared), "paragraph", "Copied"),
        block(Some(&dup), "paragraph", "A"),
        block(Some(&dup), "paragraph", "B"),
        block(Some("not-a-uuid"), "paragraph", "C"),
        block(None, "paragraph", "D"),
    ])
    .await
    .unwrap();

    let p2 = get_document_blocks(&db, user, page2.id).await.unwrap();
    assert_eq!(p2.len(), 5, "every block is stored");
    assert!(p2.iter().all(|b| b.id.to_string() != shared), "page 1's block ID is not stolen");
    assert_eq!(p2[1].id.to_string(), dup, "first occurrence keeps its ID");
    let p1 = get_document_blocks(&db, user, page1.id).await.unwrap();
    assert_eq!(p1.len(), 1, "page 1 is untouched");
    assert_eq!(p1[0].id.to_string(), shared);

    assert!(matches!(
        save_document_blocks(&db, user, page2.id, vec![block(None, "", "x")]).await,
        Err(AppError::Invalid(_))
    ));
}

#[tokio::test]
async fn deleting_a_workspace_cascades_to_documents_and_blocks() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let root = create_document(&db, user, ws.id, "Root", None).await.unwrap();
    let child = create_document(&db, user, ws.id, "Child", Some(root.id)).await.unwrap();
    save_document_blocks(&db, user, child.id, vec![block(None, "paragraph", "x")]).await.unwrap();
    let block_id = get_document_blocks(&db, user, child.id).await.unwrap()[0].id;

    ws.delete(&db).await.unwrap();

    // Proves foreign keys are enforced on every backend (SQLite needs them switched on).
    assert!(documents::Entity::find_by_id(root.id).one(&db).await.unwrap().is_none());
    assert!(documents::Entity::find_by_id(child.id).one(&db).await.unwrap().is_none());
    assert!(blocks::Entity::find_by_id(block_id).one(&db).await.unwrap().is_none());
}

#[tokio::test]
async fn a_database_from_a_newer_version_gets_a_clear_error() {
    use sea_orm::{ConnectionTrait, Statement};

    let path = std::env::temp_dir().join(format!("note-core-newer-{}.db", Uuid::new_v4()));
    let config = DbConfig { url: db::sqlite_url_for(&path), max_connections: None };
    let conn = db::connect(&config).await.unwrap();
    // Pretend a newer app version applied a migration this build doesn't have.
    conn.execute(Statement::from_string(
        sea_orm::DbBackend::Sqlite,
        "INSERT INTO seaql_migrations (version, applied_at) VALUES ('m29990101_000001_from_the_future', 0)",
    ))
    .await
    .unwrap();
    conn.close().await.unwrap();

    let err = db::connect(&config).await.expect_err("refuses to open").to_string();
    assert!(err.contains("newer version of Note Taker"), "{err}");
}

async fn memory_db() -> DatabaseConnection {
    db::connect(&DbConfig { url: "sqlite::memory:".into(), max_connections: None })
        .await
        .expect("in-memory database")
}

/// A source with a local user, nested pages (A > B > C), a trashed page and blocks.
async fn seed_for_transfer(db: &DatabaseConnection) -> Uuid {
    let user = ensure_local_user(db).await.unwrap();
    let ws = ensure_default_workspace(db, user.id).await.unwrap();
    let a = create_document(db, user.id, ws.id, "A", None).await.unwrap();
    let b = create_document(db, user.id, ws.id, "B", Some(a.id)).await.unwrap();
    let c = create_document(db, user.id, ws.id, "C", Some(b.id)).await.unwrap();
    let trashed = create_document(db, user.id, ws.id, "Old", None).await.unwrap();
    archive_document(db, user.id, trashed.id).await.unwrap();
    save_document_blocks(db, user.id, c.id, vec![
        block(None, "heading", "Deep ✓ ünïcödé"),
        block(None, "paragraph", "content"),
    ])
    .await
    .unwrap();
    create_attachment(db, user.id, ws.id, "photo.png", "image/png", vec![0, 1, 2, 3, 255]).await.unwrap();
    ws.id
}

/// PostgreSQL and MariaDB keep microseconds; SQLite keeps nanoseconds.
fn micros(t: chrono::DateTime<chrono::Utc>) -> chrono::DateTime<chrono::Utc> {
    use chrono::Timelike;
    t.with_nanosecond(t.nanosecond() / 1000 * 1000).unwrap()
}

/// Same rows with the same ids, parents, content and timestamps (to the microsecond).
async fn assert_same_notes(a: &DatabaseConnection, b: &DatabaseConnection) {
    let docs = |db: &DatabaseConnection| {
        let db = db.clone();
        async move {
            let mut d = documents::Entity::find().all(&db).await.unwrap();
            d.sort_by_key(|x| x.id);
            d.into_iter()
                .map(|x| documents::Model { created_at: micros(x.created_at), updated_at: micros(x.updated_at), ..x })
                .collect::<Vec<_>>()
        }
    };
    let blks = |db: &DatabaseConnection| {
        let db = db.clone();
        async move {
            let mut v = blocks::Entity::find().all(&db).await.unwrap();
            v.sort_by_key(|x| x.id);
            v.into_iter()
                .map(|x| blocks::Model { created_at: micros(x.created_at), updated_at: micros(x.updated_at), ..x })
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(docs(a).await, docs(b).await, "pages identical");
    assert_eq!(blks(a).await, blks(b).await, "blocks identical");
    let files = |db: &DatabaseConnection| {
        let db = db.clone();
        async move {
            let mut v = attachments::Entity::find().all(&db).await.unwrap();
            v.sort_by_key(|x| x.id);
            v.into_iter()
                .map(|x| attachments::Model { created_at: micros(x.created_at), updated_at: micros(x.updated_at), ..x })
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(files(a).await, files(b).await, "files identical");
}

#[tokio::test]
async fn transfer_copies_everything_unchanged() {
    let source = memory_db().await;
    let ws_id = seed_for_transfer(&source).await;
    let target = memory_db().await;

    let copied = crate::transfer::copy_all(&source, &target).await.unwrap();
    assert_eq!(copied, crate::transfer::count(&source).await.unwrap());
    assert_eq!((copied.documents, copied.blocks, copied.attachments), (4, 2, 1));
    assert_same_notes(&source, &target).await;

    // The copy works with the normal services: same user, same tree, trash intact.
    let user = ensure_local_user(&target).await.unwrap();
    assert_eq!(list_documents(&target, user.id, ws_id).await.unwrap().len(), 3);
    assert_eq!(list_archived_documents(&target, user.id, ws_id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn transfer_refuses_a_target_with_notes() {
    let source = memory_db().await;
    seed_for_transfer(&source).await;
    let target = memory_db().await;
    seed_for_transfer(&target).await;
    let before = crate::transfer::count(&target).await.unwrap();

    assert!(matches!(crate::transfer::copy_all(&source, &target).await, Err(AppError::Invalid(_))));
    assert_eq!(crate::transfer::count(&target).await.unwrap(), before, "target untouched");
}

/// SQLite to a real server (CI: PostgreSQL, MySQL, MariaDB) into a new database.
#[tokio::test]
async fn transfer_to_a_database_server() {
    let Ok(base) = std::env::var("TEST_DATABASE_URL") else { return };
    if base.starts_with("sqlite") {
        return;
    }
    let mut url = url::Url::parse(&base).unwrap();
    url.set_path(&format!("/nt-transfer-{}", Uuid::new_v4().simple()));
    let url = url.to_string();
    db::server::ensure_database(&url).await.unwrap();

    let source = memory_db().await;
    seed_for_transfer(&source).await;
    let target = db::connect(&DbConfig { url: url.clone(), max_connections: Some(2) }).await.unwrap();
    crate::transfer::copy_all(&source, &target).await.unwrap();
    assert_same_notes(&source, &target).await;
    target.close().await.unwrap();
    db::server::drop_database(&url).await.unwrap();
}

#[test]
fn server_urls_escape_credentials_and_validate_names() {
    use crate::db::server::{validate_database_name, Engine, ServerSettings};
    let settings = ServerSettings {
        engine: Engine::Postgres,
        host: "db.example.org".into(),
        port: 5432,
        database: "notes_work".into(),
        username: "notes@app".into(),
    };
    let url = settings.url("p@ss:/word#1").unwrap();
    let parsed = url::Url::parse(&url).unwrap();
    assert_eq!(parsed.scheme(), "postgres");
    assert_eq!(parsed.path(), "/notes_work");
    assert_eq!(parsed.username(), "notes%40app");
    assert_eq!(parsed.password(), Some("p%40ss%3A%2Fword%231"), "password is percent-encoded");

    let maria = ServerSettings { engine: Engine::Mariadb, port: 3306, ..settings.clone() };
    assert!(maria.url("x").unwrap().starts_with("mariadb://"));

    for bad in ["", "1notes", "-notes", "notes work", "notes; DROP", "a\"b", "a`b", &"x".repeat(64)] {
        assert!(validate_database_name(bad).is_err(), "{bad:?} must be rejected");
    }
    assert!(validate_database_name("Notes_2").is_ok());
    assert!(validate_database_name("venter-carl-notes-db").is_ok());
    assert!(ServerSettings { host: "bad host".into(), ..settings.clone() }.validate().is_err());
    assert!(ServerSettings { username: " ".into(), ..settings }.validate().is_err());
}

/// A rejected login explains that the database user must already exist.
/// Runs against the real servers in CI (TEST_DATABASE_URL).
#[tokio::test]
async fn rejected_login_explains_the_database_user() {
    let Ok(base) = std::env::var("TEST_DATABASE_URL") else { return };
    if base.starts_with("sqlite") {
        return;
    }
    let mut url = url::Url::parse(&base).unwrap();
    url.set_password(Some("definitely-wrong")).unwrap();
    let err = db::server::database_exists(url.as_str()).await.expect_err("wrong password").to_string();
    assert!(err.contains("must already exist on the database server"), "{err}");
}

/// Creating a database on a real server. Runs when TEST_DATABASE_URL points at
/// PostgreSQL or MariaDB/MySQL with a user allowed to create databases.
#[tokio::test]
async fn ensure_database_creates_a_missing_database_once() {
    let Ok(base) = std::env::var("TEST_DATABASE_URL") else { return };
    if base.starts_with("sqlite") {
        return;
    }
    let mut url = url::Url::parse(&base).unwrap();
    let name = format!("nt-test-{}", Uuid::new_v4().simple()); // hyphens: quoting must hold on real servers
    url.set_path(&format!("/{name}"));
    let url = url.to_string();

    assert!(!db::server::database_exists(&url).await.unwrap());
    assert!(db::server::ensure_database(&url).await.unwrap(), "created");
    assert!(!db::server::ensure_database(&url).await.unwrap(), "second call finds it");
    assert!(db::server::database_exists(&url).await.unwrap());

    // The new database is usable: migrations run and notes can be stored.
    let conn = db::connect(&DbConfig { url: url.clone(), max_connections: Some(1) }).await.unwrap();
    let user = ensure_local_user(&conn).await.unwrap();
    ensure_default_workspace(&conn, user.id).await.unwrap();
    conn.close().await.unwrap();

    db::server::drop_database(&url).await.unwrap();
}

#[test]
fn mariadb_urls_use_the_mysql_driver() {
    assert_eq!(db::driver_url("mariadb://u:p@host:3306/notes"), "mysql://u:p@host:3306/notes");
    assert_eq!(db::driver_url("mysql://u:p@host:3306/notes"), "mysql://u:p@host:3306/notes");
    assert_eq!(db::driver_url("postgresql://u:p@host/notes"), "postgresql://u:p@host/notes");
    assert_eq!(db::backend_name("mariadb://u:p@host/notes"), "MySQL/MariaDB");
}

#[test]
fn sqlite_url_from_windows_path() {
    let url = db::sqlite_url_for(std::path::Path::new(r"C:\Users\me\AppData\Roaming\app\notes.db"));
    assert_eq!(url, "sqlite://C:/Users/me/AppData/Roaming/app/notes.db?mode=rwc");
}

#[test]
fn errors_serialize_with_kind_and_message() {
    let v = serde_json::to_value(AppError::NotFound("Document")).unwrap();
    assert_eq!(v, json!({ "kind": "notFound", "message": "Document not found" }));
}

// ---------------------------------------------------------------- attachments

/// Make an attachment look old enough for the unused-file sweep.
async fn backdate(db: &DatabaseConnection, id: Uuid) {
    let mut a: attachments::ActiveModel = attachments::Entity::find_by_id(id).one(db).await.unwrap().unwrap().into();
    a.created_at = Set(chrono::Utc::now() - chrono::Duration::hours(2));
    a.update(db).await.unwrap();
}

fn image_block(url: &str) -> BlockInput {
    BlockInput { id: None, block_type: "image".into(), content: json!({ "type": "image", "props": { "url": url } }) }
}

#[tokio::test]
async fn attachments_store_and_check_ownership() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let data = vec![0u8, 1, 2, 255];

    let a = create_attachment(&db, user, ws.id, "C:\\pics/photo 1.png", "Image/PNG", data.clone()).await.unwrap();
    assert_eq!((a.file_name.as_str(), a.mime_type.as_str(), a.size), ("photo 1.png", "image/png", 4));
    let back = get_attachment(&db, user, a.id).await.unwrap();
    assert_eq!(back.data, data);

    let odd = create_attachment(&db, user, ws.id, "  ", "text/html; charset=utf-8", vec![]).await.unwrap();
    assert_eq!((odd.file_name.as_str(), odd.mime_type.as_str()), ("file", "application/octet-stream"));

    let too_big = vec![0u8; MAX_ATTACHMENT_BYTES + 1];
    assert!(matches!(create_attachment(&db, user, ws.id, "big.bin", "application/octet-stream", too_big).await, Err(AppError::Invalid(_))));

    let (intruder, other_ws) = seed_workspace(&db).await;
    assert!(matches!(get_attachment(&db, intruder, a.id).await, Err(AppError::NotFound(_))));
    assert!(matches!(create_attachment(&db, intruder, ws.id, "x", "image/png", vec![1]).await, Err(AppError::NotFound(_))));
    assert!(matches!(get_attachment(&db, user, Uuid::new_v4()).await, Err(AppError::NotFound(_))));
    assert!(create_attachment(&db, intruder, other_ws.id, "x", "image/png", vec![1]).await.is_ok());
}

#[tokio::test]
async fn unused_attachments_are_swept_after_a_grace_period() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let page = create_document(&db, user, ws.id, "Pics", None).await.unwrap();
    let used = create_attachment(&db, user, ws.id, "used.png", "image/png", vec![1]).await.unwrap();
    let unused = create_attachment(&db, user, ws.id, "unused.png", "image/png", vec![2]).await.unwrap();
    let fresh = create_attachment(&db, user, ws.id, "fresh.png", "image/png", vec![3]).await.unwrap();
    for id in [used.id, unused.id] {
        backdate(&db, id).await;
    }
    let url = format!("{FILE_URL_SCHEME}{}", used.id);
    save_document_blocks(&db, user, page.id, vec![image_block(&url), block(None, "paragraph", "hi")]).await.unwrap();

    assert_eq!(delete_unused_attachments(&db, user, ws.id).await.unwrap(), 1);
    assert!(get_attachment(&db, user, unused.id).await.is_err());
    assert!(get_attachment(&db, user, used.id).await.is_ok());
    assert!(get_attachment(&db, user, fresh.id).await.is_ok());

    // In the trash the page still uses it; deleting the page forever frees it.
    archive_document(&db, user, page.id).await.unwrap();
    assert_eq!(delete_unused_attachments(&db, user, ws.id).await.unwrap(), 0);
    delete_document_permanently(&db, user, page.id).await.unwrap();
    assert!(get_attachment(&db, user, used.id).await.is_err());
    assert!(get_attachment(&db, user, fresh.id).await.is_ok());

    let (intruder, _) = seed_workspace(&db).await;
    assert!(delete_unused_attachments(&db, intruder, ws.id).await.is_err());
}

#[tokio::test]
async fn deleting_a_workspace_deletes_its_attachments() {
    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    create_workspace(&db, user, "Second").await.unwrap();
    let a = create_attachment(&db, user, ws.id, "a.png", "image/png", vec![1]).await.unwrap();
    delete_workspace(&db, user, ws.id).await.unwrap();
    assert!(attachments::Entity::find_by_id(a.id).one(&db).await.unwrap().is_none());
}

#[test]
fn referenced_ids_finds_file_urls() {
    let id = Uuid::new_v4();
    let text = format!(r#"{{"url":"{FILE_URL_SCHEME}{id}","x":"{FILE_URL_SCHEME}nope","y":"{FILE_URL_SCHEME}"}}"#);
    assert_eq!(referenced_ids(&text), vec![id]);
}

// ---------------------------------------------------------------- search

fn search_titles(hits: &[super::search_service::SearchHit]) -> Vec<String> {
    hits.iter().map(|h| h.document.title.clone()).collect()
}

#[tokio::test]
async fn search_finds_pages_by_title_and_text() {
    use super::search_service::search_documents;

    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let garden = create_document(&db, user, ws.id, "Garden plans", None).await.unwrap();
    let notes = create_document(&db, user, ws.id, "Notes", Some(garden.id)).await.unwrap();
    let old = create_document(&db, user, ws.id, "Old gardening", None).await.unwrap();
    let odd = create_document(&db, user, ws.id, "Odd", None).await.unwrap();
    save_document_blocks(&db, user, notes.id, vec![
        block(None, "heading", "Über die Beete"),
        block(None, "paragraph", "Plant the TOMATOES next to basil in the garden."),
    ])
    .await
    .unwrap();
    save_document_blocks(&db, user, odd.id, vec![block(None, "paragraph", "100% sure, snake_case here")]).await.unwrap();
    archive_document(&db, user, old.id).await.unwrap();

    // Title matches first, then text; case-insensitive, partial words, trash left out.
    let hits = search_documents(&db, user, ws.id, "GARD").await.unwrap();
    assert_eq!(search_titles(&hits), ["Garden plans", "Notes"]);
    assert!(hits[1].snippet.contains("in the garden."), "{}", hits[1].snippet);

    // Every word must match, anywhere in the page; non-ASCII lowercases too.
    assert_eq!(search_titles(&search_documents(&db, user, ws.id, "tomato basil").await.unwrap()), ["Notes"]);
    assert!(search_documents(&db, user, ws.id, "tomato cucumber").await.unwrap().is_empty());
    assert_eq!(search_titles(&search_documents(&db, user, ws.id, "über").await.unwrap()), ["Notes"]);

    // % and _ are literal characters, not wildcards.
    assert_eq!(search_titles(&search_documents(&db, user, ws.id, "100%").await.unwrap()), ["Odd"]);
    assert_eq!(search_titles(&search_documents(&db, user, ws.id, "e_c").await.unwrap()), ["Odd"]);
    assert!(search_documents(&db, user, ws.id, "1_0").await.unwrap().is_empty());
    assert!(search_documents(&db, user, ws.id, "   ").await.unwrap().is_empty());

    // Renaming updates the index.
    update_document_title(&db, user, odd.id, "Strange Things").await.unwrap();
    assert_eq!(search_titles(&search_documents(&db, user, ws.id, "strange").await.unwrap()), ["Strange Things"]);

    // Other users can't search this workspace.
    let (intruder, _) = seed_workspace(&db).await;
    assert!(matches!(search_documents(&db, intruder, ws.id, "garden").await, Err(AppError::NotFound(_))));
}

#[tokio::test]
async fn search_indexes_pages_that_have_no_index_row_yet() {
    use super::search_service::search_documents;
    use crate::entities::search_index;
    use sea_orm::{ColumnTrait, QueryFilter};

    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;
    let page = create_document(&db, user, ws.id, "Recipes", None).await.unwrap();
    save_document_blocks(&db, user, page.id, vec![block(None, "paragraph", "Lemon cake")]).await.unwrap();
    let empty = create_document(&db, user, ws.id, "Empty page", None).await.unwrap();
    // As in a database from before search existed.
    search_index::Entity::delete_many()
        .filter(search_index::Column::DocumentId.is_in([page.id, empty.id]))
        .exec(&db)
        .await
        .unwrap();

    assert_eq!(search_titles(&search_documents(&db, user, ws.id, "lemon").await.unwrap()), ["Recipes"]);
    assert_eq!(search_titles(&search_documents(&db, user, ws.id, "empty").await.unwrap()), ["Empty page"]);
}

#[test]
fn block_text_and_snippets() {
    use super::search_service::{block_text, snippet};

    let content = json!({
        "type": "bulletListItem",
        "props": { "textColor": "red" },
        "content": [{ "type": "text", "text": "Buy ", "styles": {} }, { "type": "text", "text": "seeds", "styles": { "bold": true } }],
        "children": [
            { "type": "image", "props": { "url": "notetaker-file:x", "name": "bed.png", "caption": "Raised bed" }, "children": [] },
            { "type": "table", "content": { "type": "tableContent", "rows": [{ "cells": [
                { "type": "tableCell", "content": [{ "type": "text", "text": "A1" }] },
                { "type": "tableCell", "content": [{ "type": "text", "text": "B1" }] }
            ] }] }, "children": [] }
        ]
    });
    let mut text = String::new();
    block_text(&content, &mut text);
    for part in ["Buy seeds", "Raised bed", "bed.png", "A1", "B1"] {
        assert!(text.contains(part), "{part:?} in {text:?}");
    }
    assert!(!text.contains("notetaker-file") && !text.contains("red"));

    let long = format!("{} needle {}", "a ".repeat(100), "b ".repeat(100));
    let s = snippet(&long, &["needle"]);
    assert!(s.starts_with('…') && s.ends_with('…') && s.contains("needle"), "{s}");
    assert_eq!(snippet("Short\ntext", &["missing"]), "Short text");
    assert_eq!(snippet("İstanbul ÜBER alles", &["über"]), "İstanbul ÜBER alles");
}
fn paragraph(text: &str) -> BlockInput {
    BlockInput {
        id: None,
        block_type: "paragraph".into(),
        content: json!({ "type": "paragraph", "content": [{ "type": "text", "text": text }] }),
    }
}

#[tokio::test]
async fn offline_sync_ids_checked_saves_and_changes_since() {
    use super::sync_service::changes_since;

    let db = test_db().await;
    let (user, ws) = seed_workspace(&db).await;

    // Client-chosen IDs; creating the same page or file again returns it.
    let id = Uuid::new_v4();
    let page = create_document_with_id(&db, user, ws.id, Some(id), "Offline", None).await.unwrap();
    assert_eq!(page.id, id);
    let again = create_document_with_id(&db, user, ws.id, Some(id), "Other title", None).await.unwrap();
    assert_eq!(again.title, "Offline");
    let file_id = Uuid::new_v4();
    let file = create_attachment_with_id(&db, user, ws.id, Some(file_id), "a.png", "image/png", vec![1]).await.unwrap();
    assert_eq!(file.id, file_id);
    create_attachment_with_id(&db, user, ws.id, Some(file_id), "a.png", "image/png", vec![1]).await.unwrap();

    // A save checked against the time last seen; a stale time is a conflict.
    let first = save_document_blocks_checked(&db, user, id, vec![paragraph("one")], None).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let second = save_document_blocks_checked(&db, user, id, vec![paragraph("two")], Some(first)).await.unwrap();
    assert!(second > first);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let stale = save_document_blocks_checked(&db, user, id, vec![paragraph("three")], Some(first)).await;
    assert!(matches!(stale, Err(AppError::Conflict(_))), "{stale:?}");
    let back = get_document_blocks(&db, user, id).await.unwrap();
    assert_eq!(back[0].content["content"][0]["text"], "two", "a refused save changes nothing");
    // The time the server answered is what the next check uses.
    let stored = get_owned_document(&db, user, id).await.unwrap().updated_at;
    save_document_blocks_checked(&db, user, id, vec![paragraph("four")], Some(stored)).await.unwrap();

    // Changes since a time: changed pages with their blocks, and every page ID.
    let other = create_document(&db, user, ws.id, "Untouched", None).await.unwrap();
    let all = changes_since(&db, user, ws.id, None).await.unwrap();
    assert_eq!(all.documents.len(), 2);
    assert_eq!(all.document_ids.len(), 2);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let mark = chrono::Utc::now();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    update_document_title(&db, user, id, "Renamed").await.unwrap();
    let later = changes_since(&db, user, ws.id, Some(mark)).await.unwrap();
    assert_eq!(later.documents.iter().map(|d| d.id).collect::<Vec<_>>(), vec![id]);
    assert_eq!(later.blocks.len(), 1);
    assert!(later.document_ids.contains(&other.id));
}
