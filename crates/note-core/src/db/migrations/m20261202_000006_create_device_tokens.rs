use sea_orm_migration::prelude::*;

/// Device tokens: long-lived sign-ins for desktop apps in remote mode (D8).
/// Only a SHA-256 hash of each token is stored. Each can be revoked on its own.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(DeviceTokens::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(DeviceTokens::Id).uuid().not_null().primary_key())
                    .col(ColumnDef::new(DeviceTokens::TokenHash).string_len(64).not_null().unique_key())
                    .col(ColumnDef::new(DeviceTokens::UserId).uuid().not_null())
                    .col(ColumnDef::new(DeviceTokens::Name).string_len(255).not_null())
                    .col(super::utc_timestamp(manager, DeviceTokens::CreatedAt))
                    .col(super::utc_timestamp(manager, DeviceTokens::LastUsedAt))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_device_token_user")
                            .from(DeviceTokens::Table, DeviceTokens::UserId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(DeviceTokens::Table).to_owned())
            .await
    }
}

#[derive(Iden)]
enum DeviceTokens {
    Table,
    Id,
    TokenHash,
    UserId,
    Name,
    CreatedAt,
    LastUsedAt,
}

#[derive(Iden)]
enum Users {
    Table,
    Id,
}
