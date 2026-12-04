use sea_orm_migration::prelude::*;

/// Manual page order: `sort_order` among a page's siblings. Existing pages all
/// start at 0, so they keep their creation order (the tie-breaker) until moved.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Documents::Table)
                    .add_column(ColumnDef::new(Documents::SortOrder).integer().not_null().default(0))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(Table::alter().table(Documents::Table).drop_column(Documents::SortOrder).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum Documents {
    Table,
    SortOrder,
}
