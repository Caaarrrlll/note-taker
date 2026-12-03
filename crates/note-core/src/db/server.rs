//! Database servers (PostgreSQL, MariaDB/MySQL): connection URLs, connection
//! checks, and creating the notes database when it doesn't exist yet.
//!
//! Used by the desktop app (database-server spaces) and by note-server on
//! startup. Looking for and creating a database is backend-specific SQL by
//! nature, so it lives here and nowhere else.

use std::time::Duration;

use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::db::driver_url;
use crate::error::{AppError, AppResult};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Postgres,
    /// MariaDB or MySQL (same protocol and driver).
    Mariadb,
}

impl Engine {
    fn scheme(self) -> &'static str {
        match self {
            Engine::Postgres => "postgres",
            Engine::Mariadb => "mariadb",
        }
    }
}

/// Where a notes database lives on a server. The password is kept separately
/// (OS keychain on the desktop, an environment variable on the server).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettings {
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub username: String,
}

/// Database names go into `CREATE DATABASE` as quoted identifiers, so only allow
/// a plain, portable form: letters, digits, `_` and `-` (e.g.
/// `venter-carl-notes-db`), not starting with a digit or `-`, at most 63 long
/// (PostgreSQL's limit). No quote characters can get through.
pub fn validate_database_name(name: &str) -> AppResult<()> {
    let ok = !name.is_empty()
        && name.len() <= 63
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !name.starts_with(|c: char| c.is_ascii_digit() || c == '-');
    if !ok {
        return Err(AppError::Invalid(
            "Database name: use letters, digits, - and _ (max 63), starting with a letter or _".into(),
        ));
    }
    Ok(())
}

impl ServerSettings {
    pub fn validate(&self) -> AppResult<()> {
        let host = self.host.trim();
        if host.is_empty() || host.contains(|c: char| c.is_whitespace() || "/@?#".contains(c)) {
            return Err(AppError::Invalid("Enter the server's host name or IP address".into()));
        }
        if self.port == 0 {
            return Err(AppError::Invalid("Enter the server's port".into()));
        }
        if self.username.trim().is_empty() {
            return Err(AppError::Invalid("Enter the database user name".into()));
        }
        validate_database_name(&self.database)
    }

    /// Connection URL. The user name and password are percent-encoded, so any
    /// characters are safe in them.
    pub fn url(&self, password: &str) -> AppResult<String> {
        self.validate()?;
        let base = format!("{}://{}:{}/{}", self.engine.scheme(), self.host.trim(), self.port, self.database);
        let mut url = Url::parse(&base).map_err(|e| AppError::Invalid(format!("Invalid server address: {e}")))?;
        let bad_credentials = || AppError::Invalid("Invalid user name or password".into());
        url.set_username(self.username.trim()).map_err(|_| bad_credentials())?;
        if !password.is_empty() {
            url.set_password(Some(password)).map_err(|_| bad_credentials())?;
        }
        Ok(url.to_string())
    }
}

/// Backend and database name of a server URL, plus the URL of the server's
/// maintenance database (used to look for and create other databases).
fn split_url(url: &str) -> AppResult<(DbBackend, String, String)> {
    let mut parsed = Url::parse(url).map_err(|e| AppError::Invalid(format!("Invalid database URL: {e}")))?;
    let backend = match parsed.scheme() {
        "postgres" | "postgresql" => DbBackend::Postgres,
        "mysql" | "mariadb" => DbBackend::MySql,
        other => return Err(AppError::Invalid(format!("Not a database server URL ({other}://)"))),
    };
    let database = parsed.path().trim_start_matches('/').to_string();
    validate_database_name(&database)?;
    match backend {
        DbBackend::Postgres => parsed.set_path("/postgres"),
        _ => parsed.set_path(""),
    }
    Ok((backend, database, driver_url(parsed.as_str())))
}

/// Can we open a TCP connection to the server at all? Gives a precise reason
/// (refused, no answer, unknown host) instead of the driver's generic pool timeout.
async fn check_reachable(admin_url: &str) -> AppResult<()> {
    let url = Url::parse(admin_url).map_err(|e| AppError::Invalid(format!("Invalid database URL: {e}")))?;
    let host = url.host_str().unwrap_or_default().to_string();
    let port = url.port().unwrap_or(if url.scheme() == "mysql" { 3306 } else { 5432 });
    let target = format!("{host}:{port}");

    match tokio::time::timeout(Duration::from_secs(5), tokio::net::TcpStream::connect((host.as_str(), port))).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => Err(AppError::Invalid(format!(
            "Nothing is accepting connections on {target}. Check the host and port, and that the database server is running."
        ))),
        Ok(Err(e)) => Err(AppError::Invalid(format!("Can't reach {target}: {e}"))),
        Err(_) => Err(AppError::Invalid(format!(
            "No answer from {target} within 5 seconds. Check the host, port and any firewall in between."
        ))),
    }
}

async fn connect_admin(admin_url: &str) -> AppResult<DatabaseConnection> {
    check_reachable(admin_url).await?;
    let mut opts = ConnectOptions::new(admin_url.to_string());
    opts.max_connections(1)
        .connect_timeout(Duration::from_secs(8))
        .sqlx_logging(false);
    Database::connect(opts)
        .await
        .map_err(|e| {
            let text = e.to_string();
            // PostgreSQL: "password authentication failed"; MariaDB/MySQL: "Access denied for user".
            let login_rejected = text.contains("password authentication failed") || text.contains("Access denied for user");
            let hint = if login_rejected {
                " The user must already exist on the database server (a database login, not your Note Taker \
                 account), and user names are case-sensitive."
            } else {
                ""
            };
            AppError::Invalid(format!("Couldn't connect to the database server: {e}.{hint}"))
        })
}

async fn exists_on(admin: &DatabaseConnection, backend: DbBackend, database: &str) -> AppResult<bool> {
    let sql = match backend {
        DbBackend::Postgres => "SELECT 1 FROM pg_database WHERE datname = $1",
        _ => "SELECT 1 FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = ?",
    };
    let row = admin
        .query_one(Statement::from_sql_and_values(backend, sql, [database.into()]))
        .await?;
    Ok(row.is_some())
}

/// Whether the database in `url` exists. Also proves the server is reachable
/// and the credentials work ("Test connection").
pub async fn database_exists(url: &str) -> AppResult<bool> {
    let (backend, database, admin_url) = split_url(url)?;
    let admin = connect_admin(&admin_url).await?;
    let exists = exists_on(&admin, backend, &database).await;
    let _ = admin.close().await;
    exists
}

/// Create the database in `url` if it doesn't exist. Returns whether it was created.
pub async fn ensure_database(url: &str) -> AppResult<bool> {
    let (backend, database, admin_url) = split_url(url)?;
    let admin = connect_admin(&admin_url).await?;
    let result = async {
        if exists_on(&admin, backend, &database).await? {
            return Ok(false);
        }
        // `database` passed validate_database_name, so quoting it is safe.
        let sql = match backend {
            DbBackend::Postgres => format!("CREATE DATABASE \"{database}\""),
            _ => format!("CREATE DATABASE `{database}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"),
        };
        admin
            .execute(Statement::from_string(backend, sql))
            .await
            .map_err(|e| {
                AppError::Invalid(format!(
                    "Couldn't create database \"{database}\": {e}. The user needs permission to create databases \
                     (PostgreSQL: CREATEDB; MariaDB: CREATE), or create it yourself first."
                ))
            })?;
        Ok(true)
    }
    .await;
    let _ = admin.close().await;
    result
}

#[cfg(test)]
pub(crate) async fn drop_database(url: &str) -> AppResult<()> {
    let (backend, database, admin_url) = split_url(url)?;
    let admin = connect_admin(&admin_url).await?;
    let sql = match backend {
        DbBackend::Postgres => format!("DROP DATABASE IF EXISTS \"{database}\""),
        _ => format!("DROP DATABASE IF EXISTS `{database}`"),
    };
    admin.execute(Statement::from_string(backend, sql)).await?;
    let _ = admin.close().await;
    Ok(())
}
