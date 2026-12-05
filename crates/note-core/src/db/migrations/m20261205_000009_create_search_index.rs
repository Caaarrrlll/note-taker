use sea_orm_migration::prelude::*;

/// Search: each page's title and text, lowercased, for case-insensitive `LIKE`
/// search that works the same on every backend. Kept apart from `documents`
/// so listing pages never loads their text. Rows are filled in by the app
/// (on save, on rename, or by the first search that finds a page without one).
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // MySQL/MariaDB `TEXT` holds only 64 KB; a long page can have more.
        let mut body = ColumnDef::new(SearchIndex::Body);
        match manager.get_database_backend() {
            sea_orm::DbBackend::MySql => body.custom(Alias::new("LONGTEXT")),
            _ => body.text(),
        };
        body.not_null();

        manager
            .create_table(
                Table::create()
                    .table(SearchIndex::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(SearchIndex::DocumentId).uuid().not_null().primary_key())
                    .col(ColumnDef::new(SearchIndex::Title).string_len(255).not_null())
                    .col(body)
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_search_index_document")
                            .from(SearchIndex::Table, SearchIndex::DocumentId)
                            .to(Documents::Table, Documents::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(SearchIndex::Table).to_owned())
            .await
    }
}

#[derive(Iden)]
enum SearchIndex {
    Table,
    DocumentId,
    Title,
    Body,
}

#[derive(Iden)]
enum Documents {
    Table,
    Id,
}
