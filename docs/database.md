# Database structure

## Where the databases are

There's no single "main" database that holds the others. Every **space** in the desktop app has its **own database** with the same tables. That database is either a SQLite file on the computer or one database on a PostgreSQL/MariaDB server. The web server (`note-server`) uses **one** database for all its accounts.

The space list itself isn't in a database. It's `spaces.json` on each computer, because it has to be read before any database can be opened. Server passwords sit in the OS keychain, not in that file.

```mermaid
flowchart LR
    subgraph PC["Desktop app (this computer)"]
        SJ["spaces.json<br/>name, colour, storage"]
        KC["OS keychain<br/>server passwords"]
    end

    subgraph Local["On this computer"]
        P[("notes.db<br/>Space: Personal")]
        W[("space-&lt;id&gt;.db<br/>Space: Work")]
    end

    subgraph Server["Database server (PostgreSQL / MariaDB)"]
        S[("notes_school<br/>Space: School")]
        N[("notes<br/>note-server: all web accounts")]
    end

    NS["note-server<br/>(container)"]
    BR["Browser"]

    SJ --> P
    SJ --> W
    SJ --> S
    KC -. password .-> S
    BR -- HTTPS --> NS --> N
```

Every one of these databases has the same tables, created and upgraded automatically by the same migrations.

## Tables

```mermaid
erDiagram
    users ||--o{ workspaces : "owns"
    users ||--o{ sessions : "signs in with"
    users ||--o{ device_tokens : "desktop apps"
    workspaces ||--o{ documents : "contains"
    documents ||--o{ documents : "parent of (nested pages)"
    documents ||--o{ blocks : "made of"
    workspaces ||--o{ attachments : "files used in its pages"
    documents ||--o| search_index : "searchable text"

    users {
        uuid id PK
        varchar(255) email UK "unique"
        varchar(255) display_name
        varchar(255) password_hash "argon2; NULL for the local user"
        bool is_local "the automatic desktop user"
        timestamp created_at
        timestamp updated_at
    }

    workspaces {
        uuid id PK
        varchar(255) name "e.g. My Notes"
        uuid owner_id FK "users.id, cascade delete"
        timestamp created_at
        timestamp updated_at
    }

    documents {
        uuid id PK "a page"
        varchar(255) title "empty = shown as Untitled"
        uuid workspace_id FK "workspaces.id, cascade delete"
        uuid parent_id FK "documents.id, NULL = top level; set NULL on delete"
        bool is_archived "true = in the Trash"
        int sort_order "position among siblings; ties by created_at"
        timestamp created_at
        timestamp updated_at
    }

    blocks {
        uuid id PK "same id as the editor block"
        uuid document_id FK "documents.id, cascade delete"
        int sort_order "position on the page"
        varchar(64) block_type "paragraph, heading, pageLink, ..."
        json content "the editor's JSON for the block, incl. nested children"
        timestamp created_at
        timestamp updated_at
    }

    attachments {
        uuid id PK "blocks refer to it as notetaker-file:<id>"
        uuid workspace_id FK "workspaces.id, cascade delete"
        varchar(255) file_name
        varchar(255) mime_type "image/png, application/pdf, ..."
        bigint size "bytes, at most 15 MB"
        blob data "the file itself"
        timestamp created_at
        timestamp updated_at
    }

    search_index {
        uuid document_id PK "documents.id, cascade delete"
        varchar(255) title "lowercased"
        text body "the page's plain text, lowercased"
    }

    device_tokens {
        uuid id PK
        varchar(64) token_hash UK "SHA-256 of the device token"
        uuid user_id FK "users.id, cascade delete"
        varchar(255) name "e.g. Note Taker on <computer>"
        timestamp created_at
        timestamp last_used_at
    }

    sessions {
        varchar(64) token_hash PK "SHA-256 of the cookie token"
        uuid user_id FK "users.id, cascade delete"
        timestamp created_at
        timestamp expires_at
    }
```

SeaORM also keeps a `seaql_migrations` table with the migrations already applied. It's how a database knows which upgrades it has, and how an older app version notices that a newer one has upgraded the database.

## How the tables are used

- **users**
  - In the desktop app, each space database has exactly one user: the passwordless local user (`is_local = true`).
  - On `note-server`, each web account is a user with an argon2 `password_hash`.
- **workspaces**
  - The desktop app uses one per space database, called "My Notes", created on first open.
  - On the server, each account gets its own. Remote spaces (planned) will map one desktop space to one workspace on the server.
- **documents**
  - Pages. `parent_id` builds the page tree, so pages can be nested to any depth.
  - Siblings are shown by `sort_order`, then `created_at`. Dragging a page in the sidebar renumbers its new siblings; new pages go last.
  - Moving a page to the trash sets `is_archived` on the page and all its nested pages.
  - "Delete forever" removes the rows. Their blocks go with them through the cascade.
- **blocks**
  - Each top-level block of a page is one row, ordered by `sort_order`.
  - Nested content, such as list children, stays inside that block's `content` JSON.
  - Saving a page compares the editor's blocks with these rows and writes only the changes.
- **attachments**
  - Images and files used in pages, stored in the database with the notes, so every kind of space keeps its files and backups need nothing extra. Each file is at most 15 MB (MariaDB refuses larger packets by default).
  - They belong to a workspace, not a page: an image block copied to another page keeps working. Blocks refer to a file as `notetaker-file:<id>` (in an image or file block's `url`).
  - Files no page uses any more are deleted when a page is deleted forever. Pages in the trash still count as using their files, and files younger than an hour are kept (the block that uses a new upload is saved a moment later).
- **search_index**
  - One row per page with its title and plain text, lowercased, so search is a simple case-insensitive `LIKE` that works the same on every database. It is kept apart from `documents` so listing pages never loads their text.
  - Written when a page is saved or renamed. A search first indexes pages that have no row yet, so older databases and copies need no extra step. `note-transfer` doesn't copy it; the copy builds its own.
- **device_tokens**
  - Only used by `note-server`: desktop apps in remote mode sign in once and send `Authorization: Bearer <token>`.
  - Only the hash is stored. Each device can be removed on its own (web app → Devices).
- **sessions**
  - Only used by `note-server` for browser sign-ins.
  - Only the hash of the token is stored, so a copied database can't be used to take over a session.

## Several people on one database server

When people point database-server spaces at the same PostgreSQL or MariaDB server, each picks their own database name (the app suggests the form `surname-firstname-notes-db`), so their notes never land in the same tables.

A distinct name keeps the data **apart**, but doesn't keep it **private**. Anyone whose database user may connect to the other databases can open them. For real separation, give each person their own database user that can only use (or create) their own database:
- **PostgreSQL:** one role per person that owns its database, and `REVOKE CONNECT ON DATABASE … FROM PUBLIC`.
- **MariaDB:** grant each user privileges on its own database only.

On a work server, someone else usually manages database users, so this may need their help. Where that isn't possible, `note-server` (remote spaces) is the better fit: there, only the server holds database credentials, and each person signs in with their own account.

## Moving notes between storages

`note_core::transfer::copy_all` copies a whole notes database to an **empty** one, in any direction between SQLite, PostgreSQL and MariaDB/MySQL:
- It copies files (attachments) too, one at a time.
- It keeps every id, parent link and timestamp. Timestamps can lose precision below a microsecond on servers.
- It writes everything in one transaction, then compares the row counts.
- The source is only read. Web sessions aren't copied.

Two ways to use it:
- **In the desktop app:** Space settings → **Move to database server…** (for a local-file space) or **Move to a local file…** (for a server space). The space switches to the copy, and the original stays where it was.
- **On the command line,** for example on a server:

  ```sh
  note-transfer --from notes.db --to postgres://USER:PASSWORD@HOST:5432/surname-firstname-notes-db --create-database
  note-transfer --from mariadb://USER:PASSWORD@HOST:3306/old-notes --to backup.db --dry-run
  ```

  Put the URLs in `NOTE_TRANSFER_FROM` / `NOTE_TRANSFER_TO` instead of the arguments to keep passwords out of process listings.

  The server container includes it: `docker exec -it note-taker /app/note-transfer --help`.

## Deleting

| Deleted | Also removed |
|---|---|
| a user | their workspaces, sessions, and everything in those workspaces |
| a workspace | its pages, their blocks and its files |
| a page (delete forever) | its blocks; nested pages are deleted with it by the app, then files no page uses any more |
| a parent page row | children's `parent_id` becomes NULL (database rule, as a safety net) |

## Types per database

The same migration creates matching types on each backend:

| Column type | PostgreSQL | MariaDB / MySQL | SQLite |
|---|---|---|---|
| `uuid` | `uuid` | `binary(16)` | blob |
| timestamps | `timestamptz` | `DATETIME(6)` (UTC) | text (UTC) |
| `json` | `jsonb` | `json` | text |
| `varchar(n)` | `varchar(n)` | `varchar(n)` | text |
| `blob` (file data) | `bytea` | `LONGBLOB` | blob |
| `text` (search text) | `text` | `LONGTEXT` | text |
