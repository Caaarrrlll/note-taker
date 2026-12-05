use sea_orm_migration::prelude::*;

/// Attachments: images and files used in pages, stored in the database itself
/// so every kind of space (SQLite file, database server, Note Taker server)
/// keeps its files with its notes. They belong to a workspace, not a page, so
/// a block copied to another page keeps working.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // MySQL/MariaDB `BLOB` holds only 64 KB; elsewhere it maps to bytea/blob.
        let mut data = ColumnDef::new(Attachments::Data);
        match manager.get_database_backend() {
            sea_orm::DbBackend::MySql => data.custom(Alias::new("LONGBLOB")),
            _ => data.blob(),
        };
        data.not_null();

        manager
            .create_table(
                Table::create()
                    .table(Attachments::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(Attachments::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(Attachments::WorkspaceId).uuid().not_null())
                    .col(ColumnDef::new(Attachments::FileName).string_len(255).not_null())
                    .col(ColumnDef::new(Attachments::MimeType).string_len(255).not_null())
                    .col(ColumnDef::new(Attachments::Size).big_integer().not_null())
                    .col(data)
                    .col(super::utc_timestamp(manager, Attachments::CreatedAt))
                    .col(super::utc_timestamp(manager, Attachments::UpdatedAt))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_attachment_workspace")
                            .from(Attachments::Table, Attachments::WorkspaceId)
                            .to(Workspaces::Table, Workspaces::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Attachments::Table).to_owned())
            .await
    }
}

#[derive(Iden)]
enum Attachments {
    Table,
    Id,
    WorkspaceId,
    FileName,
    MimeType,
    Size,
    Data,
    CreatedAt,
    UpdatedAt,
}

#[derive(Iden)]
enum Workspaces {
    Table,
    Id,
}
