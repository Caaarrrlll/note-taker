//! `note-transfer`: copy a whole Note Taker database to another one.
//!
//!   note-transfer --from <URL|FILE> --to <URL|FILE> [--create-database] [--dry-run]
//!
//! URLs: postgres://, postgresql://, mariadb://, mysql://, sqlite://; a plain
//! path means a SQLite file. Database URLs contain passwords, which other users
//! of the machine can see in process listings, so both can also come from the
//! environment: NOTE_TRANSFER_FROM and NOTE_TRANSFER_TO.
//!
//! The target must be empty (or not exist yet, with --create-database). The
//! copy runs in one transaction and is checked by row count; the source's
//! notes are only read (its schema is upgraded first if it's from an older
//! version of the app).

use note_core::db::{self, DbConfig};
use note_core::transfer;

const USAGE: &str = "\
Usage: note-transfer --from <URL|FILE> --to <URL|FILE> [--create-database] [--dry-run]

  --from             source database (or set NOTE_TRANSFER_FROM)
  --to               target database (or set NOTE_TRANSFER_TO); must be empty
  --create-database  create the target database on its server if it's missing
  --dry-run          only report what would be copied

Examples:
  note-transfer --from notes.db --to postgres://USER:PASSWORD@HOST:5432/surname-firstname-notes-db --create-database
  note-transfer --from mariadb://USER:PASSWORD@HOST:3306/old-notes --to backup.db";

struct Args {
    from: String,
    to: String,
    create_database: bool,
    dry_run: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut from = std::env::var("NOTE_TRANSFER_FROM").ok();
    let mut to = std::env::var("NOTE_TRANSFER_TO").ok();
    let mut create_database = false;
    let mut dry_run = false;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--from" => from = Some(args.next().ok_or("--from needs a value")?),
            "--to" => to = Some(args.next().ok_or("--to needs a value")?),
            "--create-database" => create_database = true,
            "--dry-run" => dry_run = true,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("Unknown argument: {other}")),
        }
    }
    Ok(Args {
        from: from.ok_or("Missing --from (or NOTE_TRANSFER_FROM)")?,
        to: to.ok_or("Missing --to (or NOTE_TRANSFER_TO)")?,
        create_database,
        dry_run,
    })
}

/// A URL as given, or a plain file path turned into a SQLite URL.
fn to_url(value: &str) -> String {
    if value.contains("://") || value.starts_with("sqlite:") {
        value.to_string()
    } else {
        db::sqlite_url_for(std::path::Path::new(value))
    }
}

/// The URL without its password, for printing.
fn redact(url: &str) -> String {
    match (url.find("://"), url.rfind('@')) {
        (Some(scheme_end), Some(at)) if at > scheme_end => {
            let credentials = &url[scheme_end + 3..at];
            match credentials.split_once(':') {
                Some((user, _)) => format!("{}{user}:****{}", &url[..scheme_end + 3], &url[at..]),
                None => url.to_string(),
            }
        }
        _ => url.to_string(),
    }
}

async fn run(args: Args) -> Result<(), String> {
    let from = to_url(&args.from);
    let to = to_url(&args.to);
    let is_server = |url: &str| !url.starts_with("sqlite");

    println!("From: {}", redact(&from));
    println!("To:   {}", redact(&to));

    let source = db::connect(&DbConfig { url: from, max_connections: Some(2) })
        .await
        .map_err(|e| format!("Can't open the source: {e}"))?;
    let counts = transfer::count(&source).await.map_err(|e| e.to_string())?;
    println!(
        "Source: {} user(s), {} workspace(s), {} page(s), {} block(s), {} file(s)",
        counts.users, counts.workspaces, counts.documents, counts.blocks, counts.attachments
    );

    if args.dry_run {
        if is_server(&to) {
            match db::server::database_exists(&to).await {
                Ok(true) => println!("Target database exists (it must be empty to copy into)."),
                Ok(false) if args.create_database => println!("Target database would be created."),
                Ok(false) => println!("Target database doesn't exist; add --create-database."),
                Err(e) => println!("Can't check the target: {e}"),
            }
        }
        println!("Dry run: nothing was copied.");
        return Ok(());
    }

    let create = is_server(&to) && args.create_database;
    if create && db::server::ensure_database(&to).await.map_err(|e| e.to_string())? {
        println!("Created the target database.");
    }
    let target = db::connect(&DbConfig { url: to, max_connections: Some(2) })
        .await
        .map_err(|e| format!("Can't open the target: {e}"))?;

    let copied = transfer::copy_all(&source, &target).await.map_err(|e| e.to_string())?;
    println!(
        "Copied and checked: {} user(s), {} workspace(s), {} page(s), {} block(s), {} file(s).",
        copied.users, copied.workspaces, copied.documents, copied.blocks, copied.attachments
    );
    Ok(())
}

#[tokio::main]
async fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            if !message.is_empty() {
                eprintln!("{message}\n");
            }
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(args).await {
        eprintln!("note-transfer: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_hidden_when_printing() {
        assert_eq!(redact("postgres://notes:p@ss@db:5432/x"), "postgres://notes:****@db:5432/x");
        assert_eq!(redact("mariadb://notes@db/x"), "mariadb://notes@db/x");
        assert_eq!(redact("sqlite://C:/notes.db?mode=rwc"), "sqlite://C:/notes.db?mode=rwc");
    }

    #[test]
    fn plain_paths_become_sqlite_urls() {
        assert!(to_url("notes.db").starts_with("sqlite://"));
        assert_eq!(to_url("postgres://a@b/c"), "postgres://a@b/c");
    }
}
