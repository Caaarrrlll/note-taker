# Roadmap

A Notion-style, block-based note-taking app (Tauri v2 + Rust + SeaORM): a desktop app today, with a self-hosted web version planned.

**Direction:** a personal tool for now, possibly opened up for others once it's stable. Users choose where their notes live: a **local SQLite file** (no setup needed) or a **server database** (PostgreSQL or MySQL/MariaDB). A **transfer tool** moves an existing data set between backends, for example from local SQLite to Postgres later on. **Spaces** (e.g. Work, Personal, School) keep separate sets of notes, each with its own storage: Work could stay in a local SQLite file while Personal lives on a server database. A **self-hosted web version** (one container, e.g. on an Unraid server) serves the same app at a web URL, with real login. The desktop app can also use that server for a space (**remote mode**), so a space can follow you to any device that can reach a normal HTTPS website, for example a work laptop where only local storage is allowed for work notes but personal notes still live on your own server.

Status key: `[x]` done · `[~]` partial · `[ ]` not started

---

## Decisions

| # | Question | Decision / options | Notes |
|---|---|---|---|
| D1 | Database | **Decided:** local SQLite by default, with a connector for an existing PostgreSQL or MySQL/MariaDB server. The app never starts DB servers. | Done in Phase 1. |
| D2 | Auth / users | **Decided:** one automatic local user for the desktop app's own spaces. Real login (argon2, sessions, device tokens) lives in the web app / `note-server` (Phase 7). | The web version (Phase 7) requires real login. |
| D3 | Frontend stack | **Decided:** React + TypeScript + Vite | |
| D4 | Editor | **Decided:** BlockNote (core is MPL-2.0. Its GPL-3.0 `xl-*` packages are compatible now that the app is GPL-3.0.) | |
| D5 | Block storage | **Decided:** one row per top-level block holding BlockNote's JSON. The whole page is saved at once and diffed against stored rows. | |
| D6 | Shared server DB security | **Decided:** the Phase 7 web server *is* the API in front of the DB; shared use goes through remote spaces (D8) | If several people point the desktop app directly at one DB, each client holds DB credentials and could read everyone's data. With the web server, only the server holds the credentials and users sign in. The desktop app could later connect to that server too (see D8). |
| D7 | Web API style | Open: JSON-over-HTTP that mirrors the Tauri commands (recommended) · GraphQL · tRPC-style | Mirroring the commands keeps one service layer and lets `src/api.ts` switch transport (Tauri `invoke` vs `fetch`) with no UI changes. |
| D8 | Desktop ↔ web server | **Decided (2026-11-22):** remote mode. A desktop space can point at a self-hosted `note-server` over HTTPS instead of at a database. | One set of notes on every device without sync. Works from restricted networks (work laptops with their own VPN, hotel and office Wi-Fi), where database ports are normally blocked and only HTTPS gets out. The device never holds database credentials, only a revocable token (D6). |
| D11 | Space storage kinds | **Decided (2026-11-22):** `sqlite` (local file) · `remote` (HTTPS URL of a `note-server` + device token) · direct server DB (`postgres://`, `mysql://`) kept for development and trusted local networks only | `remote` is the normal way to put a space on a server. A direct DB connection means the client holds DB credentials and the database port has to be reachable, so it's not offered for use over the internet. |
| D12 | Repository layout | **Decided (2026-11-22):** one monorepo for the frontend and the "middleware" (desktop shell, core library, web server, tools) | The desktop app, the web server and the transfer tool share the same entities, migrations and services, and the same React frontend. One repo keeps them on one version and one CI. Layout: see Phase 7, "Architecture". |
| D9 | What a space maps to | **Leaning:** a space = one storage connection + one workspace in it | A space's notes live wholly in its own storage, so Work and Personal can use different databases. Several spaces may share one server database as separate workspaces. The space list itself is local app config, because it has to exist before any database is opened. |
| D10 | Space encryption | **Leaning:** optional end-to-end encryption per space, done in the app (not by the database) | Encrypting in the app protects the data on every backend (SQLite file, Postgres, MariaDB) and against anyone who can read the database, including a server admin or a stolen backup. SQLCipher would only cover local SQLite files. Cost: no server-side search, and a lost passphrase means lost notes. |

---

## Phase 0: Foundations

- [x] Tauri v2 project skeleton
- [x] SeaORM entities and migrations: users, workspaces, documents, blocks (Postgres only so far)
- [x] Migrations run on startup
- [x] Document commands: create, get, list, rename, archive
- [x] Workspace commands: create, list
- [x] `.env` configuration (`DATABASE_URL`) through dotenvy, plus `.env.example`
- [x] Agent docs (AGENTS.md / CLAUDE.md) and this roadmap
- [x] D1 decided

## Phase 1: Multi-database support

The same code and migrations run on SQLite, PostgreSQL and MySQL/MariaDB. The app **does not start or manage database servers**. It defaults to a local SQLite file and can connect to an existing server database the user provides.

**Configuration**
- [x] Enable the SeaORM features `sqlx-sqlite`, `sqlx-postgres` and `sqlx-mysql`
- [x] Choose the backend from the `DATABASE_URL` scheme: `sqlite://`, `postgres://`, `mysql://` (MariaDB uses `mysql://`)
- [x] If `DATABASE_URL` is unset, default to SQLite at `<app_data_dir>/notes.db`, with no config needed
- [x] Optional `DATABASE_MAX_CONNECTIONS`
- [x] Pass the DB connection through Tauri managed state instead of a global (makes services testable)
- [x] Connection settings screen in the app _(superseded by per-space storage settings: Space settings, Phase 6)_

**Schema portability**
- [x] Removed the Postgres-only `'{}'::jsonb` default. JSON is always set in code.
- [x] Timestamps are `DateTimeUtc`, set in code by a `before_save` hook (`created_at` on insert, `updated_at` on every save)
- [x] Timestamp columns use `DATETIME(6)` on MySQL/MariaDB (avoids the 2038 overflow of `TIMESTAMP` and keeps microseconds) and timestamptz elsewhere
- [x] UUIDs round-trip on all backends (Postgres `uuid`, MySQL `binary(16)`, SQLite blob)
- [x] Explicit string lengths on every string column
- [x] Rule: no raw, backend-specific SQL (documented in AGENTS.md)

**Testing**
- [x] Service tests run on in-memory SQLite by default (`cargo make test`)
- [x] `TEST_DATABASE_URL` runs the same tests against any existing Postgres or MySQL/MariaDB database
- [x] Verified in CI: all tests pass on SQLite, PostgreSQL 17, MySQL 8.4 and MariaDB 11.4
- [x] CI workflow (`.github/workflows/ci.yml`): frontend build, clippy, SQLite tests, plus PostgreSQL, MySQL and MariaDB tests in CI service containers. Passing.

## Phase 2: Database transfer tool

Move all data from one backend to another, for example from a local SQLite file to Postgres or MariaDB on a server.

**Design**
- Move entities and migrations into a shared crate (for example `crates/note-db`) so the app and the tool use exactly the same schema. This turns the repo into a Cargo workspace.
- CLI binary: `note-transfer --from <URL> --to <URL> [--dry-run] [--batch-size N] [--force]`
- Steps:
  1. Connect to both. Run all migrations on the target, and refuse if the source is on an older schema version than the tool.
  2. Check that the target is empty. Abort unless `--force` is given.
  3. Copy in foreign-key order: users, workspaces, documents, blocks. For documents, insert with `parent_id = NULL` first, then set parents in a second pass, so the self-reference never fails.
  4. Insert in batches inside one target transaction, and roll everything back on any error.
  5. Verify that row counts match per table, plus a checksum of IDs. Print a summary.
- Never modify the source. Recommend a backup first (copying the SQLite file is enough).

**Tasks**
- [x] Convert the repo to a Cargo workspace and extract the `note-db` crate _(done as `crates/note-core` (D12))_
- [x] `note-transfer` CLI (clap) with the steps above _(`crates/note-transfer`, plain argument parsing; URLs or file paths, also via NOTE_TRANSFER_FROM/TO so passwords stay out of process listings; `--create-database`)_
- [x] `--dry-run`: report counts without writing _(source counts and whether the target exists)_
- [x] Tests: SQLite to SQLite in the default suite. SQLite to Postgres and SQLite to MySQL when `TEST_DATABASE_URL` is set, and in CI. _(core: copy unchanged, refuse a non-empty target, SQLite to PostgreSQL/MySQL/MariaDB in CI; desktop: move storage end to end)_
- [x] Later: in-app "Move my data" screen calling the same library code _(Move to database server / Move to a local file in space settings)_
- [x] Docs: a "Moving from SQLite to a server DB" guide in the README _(in `docs/database.md`)_

## Phase 3: Usable backend

- [x] Local user created on first run and signed in automatically (Session state)
- [x] Login scaffolding: `Session`, argon2 password hashing, `register`/`login` services with tests
- [ ] Login screen + `login`/`register`/`logout` commands (when needed, see D6)
- [x] Default workspace ("My Notes") on first run
- [x] Block commands: `get_document_blocks`, `save_document_blocks` (one transaction, diffs against stored rows, keeps `created_at`)
- [x] Page tree: `list_documents` returns `parentId`, and the frontend builds the tree
- [x] `move_document` with cycle and same-workspace checks (no UI yet)
- [x] Archive cascades to nested pages
- [x] Trash backend: `list_archived_documents`, `restore_document` (with nested pages; restores to top level if the parent is still trashed), `delete_document_permanently` (trashed pages only)
- [x] Set `updated_at` on every update
- [x] Fix `get_document` so it no longer hides DB errors as "not found"
- [x] Typed `AppError`, sent to the frontend as `{ kind, message }`
- [x] Ownership checks on every command (user comes from the session, never from the frontend)

## Phase 4: Frontend MVP

- [x] Vite + React + TypeScript, wired into Tauri (`devUrl`, `beforeDevCommand`, `frontendDist`)
- [x] `@tauri-apps/api` with typed wrappers (`src/api.ts`)
- [x] App shell: sidebar page tree and editor pane, light/dark following the OS
- [x] BlockNote editor: loads and saves through the backend
- [x] Autosave with debounce, saves run in order, "Saving… / Saved" indicator
- [x] Create, rename, delete (archive) and nest pages from the sidebar
- [x] Block types: everything BlockNote ships (headings, lists, to-dos, quote, code, tables, ...) via the `/` menu and markdown shortcuts
- [x] "Page" item in the `/` menu: creates a nested page and inserts a live link block to it (`pageLink`)
- [x] Deleting a `pageLink` block moves its subpage to the trash. Undo, or pasting the link back, restores it.
- [x] Pending saves (content and title) finish before the window closes (`onCloseRequested` + `pendingSaves.ts`, 3 s timeout)
- [x] Move pages in the sidebar (drag and drop, uses `move_document`) _(drop onto a page to nest it; a strip at the bottom moves it back to the top level; checked with a real mouse in the desktop app in v0.7.1)_
- [x] Manual page order (v0.6.2): drop on the top or bottom edge of a page to put the dragged page before or after it. Stored as `documents.sort_order` (migration 7; existing pages keep creation order); `move_document` takes an optional `position`, and new pages go last
- [x] Settings screen: per-space storage _(Space settings… in the space menu: name, colour, and where the space is stored; see Phase 6)_
- [x] Frontend tests (Vitest + mocked `invoke`) _(`npm test`, in CI too: the Obsidian converter, Markdown export, drawing strokes, keyboard shortcuts, pending saves, and `api.ts` against a mocked Tauri `invoke` (space ID on every command, upload headers, file URLs) in v0.14.0. Components are covered by the E2E checks in a real browser instead)_

## Phase 5: Quality of life

- [x] Full-text search (v0.9.0): `Ctrl+K` (or Search in the sidebar) finds pages by title and text, with the page's place in the tree and a snippet with the words highlighted. Kept simple instead of one engine per backend: each page's title and plain text are stored lowercased in `search_index` (migration 9), and a search is a case-insensitive substring match (`LIKE '%word%'`, every word required) that runs the same on SQLite, PostgreSQL and MariaDB/MySQL. Partial words match; no stemming. Title matches rank first, then the most recently changed. Rows are written on save and rename, and a search indexes pages that have none yet (older databases, copies). Fine at notes scale (the 180-page test vault answers in a few ms); revisit with FTS5/`tsvector`/`FULLTEXT` only if it gets slow
- [x] Drag and drop for blocks and pages _(blocks: BlockNote's drag handle; pages: sidebar. The desktop window has Tauri's file-drop handler off (`dragDropEnabled: false`), which on Windows otherwise blocks drag and drop inside the page)_
- [x] Trash panel: restore, or delete forever (two-step). The sidebar trash icon moves a page to the trash in one click.
- [x] Keyboard shortcuts (v0.14.0): on top of `Ctrl+K` (search), `Ctrl+\` (sidebar), `Ctrl+1`–`9` (spaces) and the editor's own keys: `Ctrl+Alt+N` new page, `Alt+Left`/`Alt+Right` or `Ctrl+[`/`Ctrl+]` back and forward through opened pages, `Alt+Up` parent page, `F2` rename, `Ctrl+S` save now, and `Ctrl+/` (or space menu → Keyboard shortcuts) for the list. Cmd on Apple keyboards, where Option+arrows stay with the text cursor (`Cmd+Option+Up` for the parent page). Matched on the typed character, so AltGr characters never trigger one (`web/src/shortcuts.ts`)
- [x] Light and dark theme _(follows the OS by default; space menu → Theme: System / Light / Dark, saved per device)_
- [x] Markdown import and export (v0.12.0): space menu → Export as Markdown… saves the space's pages (not the trash) as a zip: one `.md` file per page, subpages in a folder named after their page, links between pages as relative links, and images, files and drawings (as SVG) in `attachments/`. Runs in the frontend (`web/src/markdown/export.ts`), so it works for every kind of space; the browser downloads the zip and the desktop app asks where to save it. Import is the Obsidian import, which works for any folder of Markdown files and now also reads Markdown links to notes, so an export imports back with its tree, links and files
- [x] Obsidian import (v0.7.0): pick a vault folder and import it into a space (space menu → Import from Obsidian…). Runs in the frontend through the normal commands, so it works for every kind of space and in the web app. Notes are parsed with BlockNote's Markdown parser after converting Obsidian syntax (`web/src/obsidian/`)
  - Folders become pages, with their notes nested inside; a note and a folder with the same name (`A.md` beside `A/`, or `A/A.md`) merge into one page. Hidden folders (`.obsidian`, `.trash`) are left out. The vault root is the folder holding `.obsidian/`, even when the user picks the folder above it (v0.7.1)
  - `[[Note]]` and `[[Note|alias]]` wikilinks become page links, resolved by path, note name or frontmatter alias after every page exists (unresolved links stay as plain text). A link alone on a line becomes a page block. Links to pages use the `notetaker-page:` scheme and open the page when clicked
  - YAML frontmatter is dropped from the content (tags/properties kept as a line of text until pages have properties)
  - Callouts (`> [!note]`) become quotes. Embedded images and files come along as image/file blocks since v0.8.0 (Phase 9); embeds of files that aren't in the vault, and files no note uses, are listed in the report
  - Imports into an empty space, or into a new top-level page, so nothing existing is overwritten; a report shows pages created and anything skipped
- [ ] _Parked until someone asks for it:_ Notion import (from Notion's Markdown & CSV export: pages and sub-pages, links between them; databases as plain tables at first)

## Phase 6: Spaces (Work / Personal / School)

A level above pages: separate **spaces** such as Work, Personal and School, each with its own page tree, trash and **storage setting**. Example: Work stays in a local SQLite file on this machine, while Personal lives on a server database (Postgres/MariaDB on Unraid) so it is available from other machines.

"Sync" here means the space *lives on the server*. A server space uses **remote mode** (D8, D11): the app talks HTTPS to a self-hosted `note-server` (Phase 7), never to the database itself. Since v0.13.0 the desktop app also keeps a copy of each remote space and works on that copy, so the space stays usable without a network (see "Offline with sync" below).

**Storage is chosen per space, independently.** Any mix is allowed: space X on the server, space Z local only, and each space can be switched later (see "Moving a space between storages"). A local-only space never contacts the server, not even for metadata, and the space list itself (`spaces.json`) stays on the device.

Typical setup: a **Work** space in a local SQLite file on the work laptop (work notes never leave it), and a **Personal** space in remote mode for things learned along the way, reachable from the work laptop, a home PC and the browser alike.

**Model** (D9)

_Status: local SQLite spaces work (switcher, new/settings/remove, choose or move the file). Remote and direct-DB spaces, keychain secrets and "test connection" come with Phase 7._

- [x] Space list in a local config file (`spaces.json` in the app config dir): ID, name, colour/icon, storage kind (D11: `sqlite` with a file path, `remote` with a server URL, or a direct DB URL for development), last-opened page
- [x] Secrets in the OS keychain (Windows Credential Manager / Secret Service / macOS Keychain), not in `spaces.json`: the device token of a `remote` space, or the password of a direct DB connection _(done for database-server spaces: password per space in the keychain via `keyring`; device tokens come with remote spaces)_ _(remote spaces: the device token, under the same keychain entry as database passwords)_
- [x] First run: one "Personal" space on the default local SQLite file. Existing installs migrate to that space without moving data.
- [x] `DATABASE_URL` keeps working as a dev/CI override for the default space

**Backend**
- [x] Hold one connection pool per open local or direct-DB space (opened lazily, closed when a space is removed). Migrations run per connection, as today.
- [x] `remote` spaces hold an HTTP client instead of a pool. Each command is forwarded to the server's matching JSON endpoint (Phase 7, D7) with the device token; the server runs the same services. Needs Phase 7 first. _(`apps/desktop/src/remote.rs`; each note command forwards to `POST /api/<command>` with `Authorization: Bearer`; HTTPS required except on localhost)_
- [x] Commands take a `space_id`; services stay unchanged (they already take a connection and `user_id`)
- [x] Each space's database keeps its own local user and workspace, created on first connect, as today
- [x] "Test connection" command for the settings screen _(`test_server_connection`: TCP check with a precise reason, then login and "does the database exist")_
- [x] Tests: two spaces on different SQLite files stay isolated

**Frontend**
- [x] Space switcher at the top of the sidebar (name + colour), with keyboard shortcut
- [x] Space settings: rename, colour, storage (local file, or remote: server URL + sign in to get a device token; the direct DB form only in a developer section), test connection, remove space (data is never deleted by removing a space) _(database-server form done: engine, host, port, database, user, password with show/hide toggle, test connection, create database; remote sign-in still to do)_ _(remote: server address, email, password with toggle, Test connection, Sign in again)_
- [x] Local SQLite location per space: pick where the space's database file lives (file picker via the Tauri dialog plugin). Options: create a new file in a chosen folder, open an existing `notes.db`, or move the current file to a new folder (copy, verify, switch; the old file is kept until the user deletes it). The path is stored in `spaces.json`; default stays `<app_data_dir>/<space>.db`. Warn when the folder is cloud-synced (OneDrive, Dropbox, Google Drive): opening the same file from two machines at once can corrupt it.
- [x] Clear status when a server space is unreachable (with retry), without blocking the other spaces _(the space shows "Couldn't open" with the reason and Retry; other spaces are unaffected; 10 s connect timeout)_
- [x] Remember the last open page per space

**Database-server spaces** (direct PostgreSQL / MariaDB, for a server on your own network)
- [x] Storage choice in "New space": **This computer** (SQLite file) or **Database server**
- [x] Server settings: engine, host, port, database name (suggested from the space name), user, password with a show/hide toggle; the password goes to the OS keychain, never `spaces.json`
- [x] "Create the database if it doesn't exist" (`note_core::db::server::ensure_database`; the user needs CREATEDB / CREATE rights). The database name is validated strictly because it goes into `CREATE DATABASE`.
- [x] Edit a server space's connection later (new host or password); an empty password keeps the saved one
- [x] `note-server` creates its own database on start too (`CREATE_DATABASE`, default on)
- [x] Database name chosen per person (placeholder `surname-firstname-notes-db`, no auto-suggestion), checked live as you type: invalid characters are named, and Test/Create stay disabled until it's valid
- [x] Docs/hint for shared servers: a distinct name keeps data apart but not private. Real separation needs one database user per person (often needs the server admin at work); otherwise use remote spaces via `note-server`. Documented in `docs/database.md`.

**Remote spaces** (a desktop space on your Note Taker server)
- [x] New space → **Note Taker server**: address, email, password; links the server workspace named like the space (created if missing)
- [x] Web app: the account's workspaces are its spaces (switcher + New space), so a remote space shows up in the browser under the same name
- [x] Signed out (device removed or token gone): the space says so and Space settings → Sign in again restores it
- [x] Space settings → **Move to Note Taker server…** for file and database-server spaces: signs in, copies every page (tree, trash, page links remapped to the new page IDs) into the empty server workspace named like the space, checks page and block counts, then switches the space; the old file/database is kept. This is how a space becomes reachable over the internet without exposing the database.
- [x] Rename/remove server workspaces from the web app _(Space settings in the web app; removing deletes the workspace with its pages after typing its name; the last one can't be removed. Renaming a remote space on the desktop renames the server workspace too)_

**Moving a space between storages**
- [x] "Move to server" / "Move to local file" in space settings, using the Phase 2 transfer tool's library code _(database servers; Note Taker server via "Move to Note Taker server…" above)_
- [x] Copy first, verify row counts, then switch the space over; the old storage is kept until the user deletes it _(`note_core::transfer::copy_all`: one transaction, ids and timestamps kept, counts compared)_

**Encryption** (optional, per space; D10)

Goal: notes stay unreadable to anyone who gets at the database itself (a copied SQLite file, a leaked backup, someone with access to the Unraid server or the DB credentials). Data is encrypted and decrypted only inside the app.

- [ ] Per-space passphrase. Key derivation with Argon2id (already a dependency) into a key-encryption key.
- [ ] A random data key per space, stored in the database only in wrapped (encrypted) form. Changing the passphrase re-wraps the data key without re-encrypting every note.
- [ ] Authenticated encryption (XChaCha20-Poly1305 or AES-256-GCM) with a fresh random nonce per value. Encrypt page titles and block content; also bind each value to its row ID, so ciphertext can't be swapped between rows unnoticed.
- [ ] Schema: an encryption marker + wrapped key + passphrase check value on the workspace. Titles and block content need columns that fit ciphertext (titles outgrow `VARCHAR(255)`, content becomes an encrypted blob instead of JSON). Needs a new migration, portable across all three backends.
- [ ] Unlock flow: ask for the passphrase when the space is opened. Optionally remember the key in the OS keychain. Lock the space again on demand or after idle time.
- [ ] Recovery key shown once when encryption is turned on. Without the passphrase or recovery key, the notes cannot be recovered, by design. The UI must say this plainly.
- [ ] Turn encryption on or off for an existing space by re-writing its data (reuses the "move space" copy-verify-switch steps).
- [ ] Search in encrypted spaces runs locally over decrypted pages only. The Phase 5 database full-text search can't index encrypted content.
- [ ] Web version (Phase 7): to stay end-to-end, encryption has to run in the browser (WebCrypto), so the server never sees keys or plaintext.
- [ ] Documented limits: structure and metadata stay visible (number of pages, nesting, sizes, timestamps). Encryption protects data at rest, not a machine where the space is unlocked.
- [ ] Tests: round trip, wrong passphrase, tampered ciphertext is rejected, passphrase change, and no plaintext title or content in the raw database rows.

**Offline with sync** (remote spaces keep working without a network)

Goal: with no network (or the server unreachable), a remote space still shows the notes as of the last sync and can be edited; everything changed meanwhile is sent to the server once it is reachable again.

Done in v0.13.0, **local-first** (decided 2026-12-05): the app always reads and writes the device's copy, and a background sync talks to the server (`apps/desktop/src/sync.rs`).

- [x] Local copy per remote space: `remote-<space id>.db` in the app data folder, the same schema as any space (pages, blocks, trash, search index), with the server's IDs. Made by a full sync the first time the space is opened (that needs the server), then kept in sync.
- [x] All commands of a remote space read and write the copy, online or not. The sidebar shows "Synced 21:05", "Offline, last synced …" or "Signed out", and how many changes are waiting; clicking it syncs now.
- [x] Every change is also written to an outbox (`sync_outbox`, in the same transaction): the server command and its arguments. Consecutive autosaves of a page replace each other. It's in the SQLite file, so it survives restarts; a remote space with changes waiting can't be removed.
- [x] Sync: about 1.5 s after a change and every 30 s. It sends the outbox in order, then pulls the server's changes into the copy. Pages created offline keep their IDs on the server (`create_document` and file uploads accept a client-chosen ID), so links between them keep working. Pages with changes still waiting are left alone by the pull.
- [x] Conflicts: a page save carries the page's `updated_at` as last seen from the server; if it changed there since, the server refuses (`409 conflict`), and this device's version becomes a new page "<title> (conflicted copy <time>)" next to it, while the pull brings the server's version. A save of a page deleted on the server becomes such a copy too. Nothing is overwritten silently. Not covered: two devices editing the same page *at the same moment while both online* (as before: the last save wins).
- [x] Server support: `sync_changes` (pages changed since a time, with their blocks, plus every page ID so deletions are noticed); each sync re-reads two minutes of overlap.
- [x] Files: kept in the copy the first time they're shown, so pages you've looked at show their images offline; files added offline are uploaded with the same ID.
- [x] Tests: `remote_copy_syncs_offline_changes_and_keeps_conflicts` (desktop, against a real note-server: first pull, offline edits and a new page with an image, unreachable server, outbox after a restart, conflict copy, deletions, file caching, no churn on a quiet sync); core test for client IDs, checked saves and `changes_since` on every backend.
- [ ] Check by hand in the desktop app: unplug the network, edit, reconnect.

## Phase 7: Self-hosted web app (container)

Run the same app in a browser, served from one container on a home server (e.g. **Unraid**) at a web URL. The React frontend already runs in a browser. What's missing is an HTTP server around the existing Rust services, and real authentication.

**Architecture**
- [x] Monorepo (D12): one repository, one Cargo workspace plus the frontend package. Proposed layout:

  ```
  note-taker/
  ├── Cargo.toml             workspace: members = crates/*, apps/desktop
  ├── crates/
  │   ├── note-core/         entities, migrations, services, errors (no Tauri, no HTTP)
  │   ├── note-server/       axum web server: JSON API + serves the built frontend
  │   └── note-transfer/     Phase 2 CLI
  ├── apps/desktop/          Tauri shell (today's src-tauri): commands call note-core, or forward
  │                          to note-server for remote spaces
  ├── web/                   React + Vite frontend (today's src/), built once for both targets
  ├── migrations/            (or inside note-core)
  └── Dockerfile             builds web/ + note-server into one image
  ```

  Move in small steps that each build and pass the tests: create the workspace and `note-core` first (Phase 2 needs it), then move `src-tauri` and `src`, then add `note-server`. The Tauri app, web server and transfer tool all depend on `note-core`.

  - [x] Step 1: Cargo workspace at the repo root + `crates/note-core` (entities, migrations, services, errors, tests). `src-tauri` depends on it; build output moved to the root `target/`.
  - [x] Step 2: move `src-tauri` to `apps/desktop` and `src` to `web/` (Vite root is `web/`, one `package.json` at the repo root)
  - [x] Step 3: add `crates/note-server`
- [~] Shared API types: request and response structs live in `note-core` (or a small `note-api` crate), used by the server and by the desktop's remote client, so both sides can't drift. Generate the TypeScript types for `web/` from them (e.g. `ts-rs` or `specta`) instead of writing them twice. _(response types live in `note_core::api`; TypeScript types are still written by hand)_
- [x] Web server binary (`note-server`, using axum): JSON endpoints mirroring the Tauri commands (D7), serving the built frontend as static files on the same port _(`POST /api/<command>` with the same names and camelCase JSON as the Tauri commands)_
- [x] `src/api.ts`: choose the transport at build time (`invoke` in the desktop app, `fetch` in the web build). Components stay unchanged. _(`vite --mode web` builds the web target)_
- [x] Web build of the frontend: no Tauri-only APIs in the browser (e.g. the window-close hook becomes `beforeunload` / `visibilitychange` + `navigator.sendBeacon`) _(`visibilitychange` flush + a `beforeunload` prompt while saves are in flight)_
- [x] Health endpoint (`/healthz`) for container health checks _(plus `note-server healthcheck` for the container)_

**Authentication** (required: the app will be reachable over the network)
- [x] Login and register screens, using the existing `auth_service` (argon2)
- [x] Sessions: random session IDs in a DB `sessions` table, sent as `HttpOnly`, `Secure`, `SameSite=Lax` cookies, with expiry and logout _(only a SHA-256 hash of each token is stored)_
- [x] Per-request user: replace the app-wide `Session` with a user from the session cookie. Services already take `user_id` and check ownership.
- [x] First-run setup: the first visitor creates the admin account. After that, registration is closed by default (`REGISTRATION=closed|invite|open`). _(first account via setup; `REGISTRATION=closed|open`; no invites or admin role yet)_
- [x] **Device tokens** for desktop clients in remote mode (D8): signing in from the desktop app creates a long, random token stored hashed in a `device_tokens` table (user, device name, created, last used), sent as `Authorization: Bearer`. The app keeps it in the OS keychain. A "Devices" page lists them and revokes one without touching the others (e.g. a lost or returned work laptop). Browser sessions keep using cookies. _(`device_tokens` table (hashes only), `POST /api/auth/device`, `/api/auth/device/sign-out`, `list_devices`/`revoke_device`; Devices dialog in the web app. Token in the keychain; removing a space signs the device out)_
- [x] Rate-limit login attempts. Constant-time handling of unknown emails. _(10 failures per email / 15 min; unknown emails get a dummy hash check)_
- [x] CSRF protection for state-changing requests (SameSite cookies + an origin check) _(required `X-Requested-With: note-taker` header + SameSite=Lax; no CORS)_
- [x] Change password (web app: space menu → Change password…). Signs out every other browser session and every device token; this browser gets a fresh session.
- [ ] An admin can disable users
- [ ] _To reconsider:_ password reset. Anyone who can reset a password can take over the account and its notes, so there is no reset over the web and no admin account that can do it. If one is ever added, it should only be a command run on the server itself (`docker exec … note-server reset-password <email>`), which already needs access to the host and the database
- [ ] Later: optional OIDC / reverse-proxy auth (Authelia, Authentik), common on Unraid setups

**Container**
- [x] Multi-stage `Dockerfile`: Node builds the frontend, Rust builds `note-server`, and a slim runtime image (non-root user) contains just the binary and static files
- [x] Configuration via environment variables: `DATABASE_URL` (defaults to SQLite at `/data/notes.db`), `PORT`, `PUBLIC_URL`, `REGISTRATION`, `SESSION_TTL` _(`SESSION_TTL_DAYS`, `COOKIE_SECURE`, `DATA_DIR`; `PUBLIC_URL` turned out unnecessary)_
- [x] `/data` volume for the SQLite database (and attachments later)
- [x] GitHub Actions: build and push the image to GHCR (`ghcr.io/caaarrrlll/note-taker`) on version tags, for `linux/amd64` (plus `arm64` if cheap) _(`release.yml` on `v*` tags, linux/amd64 only; runs on every release)_
- [x] Unraid Community Applications template (XML): port, `/mnt/user/appdata/note-taker` → `/data`, environment variables _(`deploy/unraid/note-taker.xml`, runs as 99:100)_
- [x] Docs: running behind a reverse proxy with HTTPS (Caddy / SWAG / Nginx Proxy Manager / Traefik), and trusting `X-Forwarded-*` headers only from the proxy _(`docs/self-hosting.md`; the server reads no `X-Forwarded-*` headers)_
- [x] Docs, network exposure: publish **only** the proxy's HTTPS port. The database stays on the server's private network and its port is never forwarded or published; only `note-server` connects to it, with its own database user. Clients (browser and desktop remote mode) need nothing but HTTPS, so they work from networks that block everything else.
- [x] Docs: backups (copy the SQLite file, or use a Postgres/MariaDB container on the same server via `DATABASE_URL`)

**Tests**
- [x] HTTP API integration tests (auth required, ownership enforced, cookie flags, device token create/use/revoke) _(10 tests in `note-server`, incl. device sign-in, use, revoke, self sign-out and the shared login limit)_
- [x] Desktop remote-mode tests against a test server: open, edit and save a page in a remote space; a revoked token gives a clear "signed out" state _(desktop test against an in-process note-server: sign in, link workspace, page and blocks round trip, sign-out gives `unauthenticated`)_
- [x] CI: build the container image on every PR, and smoke-test `/healthz` and login _(`docker` job: build, then smoke-test health, setup, an authenticated call and the web app)_

## Phase 8: Going public

- [x] Resolve D6 (shared DB security) and D2 (auth) _(web app has real login; desktop clients reach shared data only through `note-server` with revocable device tokens, never with DB credentials)_
- [x] LICENSE: GPL-3.0-or-later
- [x] README with a screenshot
- [ ] Contributing guide
- [x] App icon set (source: `apps/desktop/icons/app-icon.svg`, regenerate with `cargo make icons`)
- [x] Bundling: Windows `.msi` + NSIS `.exe` (verified locally), Linux `.deb` + `.rpm` + AppImage (built in CI)
- [x] Release workflow (`.github/workflows/release.yml`): push a `v*` tag to build Windows and Linux installers into a draft GitHub release, which is published once every build has passed.
- [x] Bundle identifier changed to `com.caaarrrlll.notetaker` (the old `.app` ending clashed with macOS bundles)

**Release builds (GitHub Actions)**

Every release should offer an installer *and* a standalone (portable) build for each platform, published automatically by `release.yml`.

- [x] Installers: Windows `.msi` + NSIS `.exe`, Linux `.deb` + `.rpm`
- [x] Linux standalone: AppImage (runs without installing)
- [x] Windows standalone: portable `.zip` (v0.6.2) with `Note Taker.exe` and a `portable.txt` marker, zipped in a `release.yml` step. The marker turns off self-update (the updater would install a second copy); data still lives in the user profile. Needs WebView2, which Windows 10/11 already ship.
- [ ] Portable mode: when a `data/` folder (or `portable` marker file) sits next to the executable, keep `notes.db` and settings there instead of the app data dir, so a USB stick or synced folder carries the notes along. Document this in the README.
- [ ] Linux standalone tarball (`.tar.gz` with the binary) for distros where AppImage is awkward. Optional; only if asked for.
- [ ] Clear asset names in the release (`NoteTaker-<version>-windows-x64-setup.exe`, `...-windows-x64-portable.zip`, `...-linux-x64.AppImage`, ...) and a short "which file do I want?" note in the release body
- [x] SHA-256 checksums file attached to each release _(`SHA256SUMS.txt`, made by the `publish` job from the release's own files before it is published)_
- [x] Publish step: the `publish` job makes the draft public once every build has passed (since v0.5.0). To review by hand instead, remove that job (`docs/releasing.md`).
- [ ] Smoke test before publishing (installer installs, app starts)
- [ ] macOS: `.dmg` installer and a standalone `.app` in a `.zip` (both need signing and notarization, see below)
- [x] Web build (Phase 7): container image on GHCR, published from the same tag
- [ ] Code signing (Windows SmartScreen warns on unsigned installers)
- [ ] macOS signing and notarization, so macOS builds open without warnings
- [x] Auto-update (Tauri updater plugin + signed update manifests): quiet check at startup, "Check for updates…" in the space menu, install and restart. Updates come from the latest *published* release (`docs/releasing.md`); Windows installers and the Linux AppImage update themselves.
- [ ] Single version source (`tauri.conf.json`, `package.json` and `Cargo.toml` are bumped by hand today)

## Phase 9: Images and file attachments

Goal: images and files in pages: upload, paste or drop them in the editor, and bring them along when importing from Obsidian (and later Notion). Today an import lists them in its report and skips them.

**Design (kept simple):**
- **Stored in the space's database**, in a new `attachments` table: `id`, `workspace_id`, `document_id` (FK, cascade), `file_name`, `mime_type`, `size`, `data` (binary), `created_at`.
  - One place for everything, so it works the same for a SQLite file, a PostgreSQL/MariaDB space and a Note Taker server. Backups, `note-transfer` and "Move to Note Taker server" keep working.
  - Downside: the database grows with the files. That is fine for notes-sized attachments; there is a per-file size limit (25 MB to start).
  - MySQL/MariaDB needs `LONGBLOB` (plain `BLOB` stops at 64 KB). The migration branches on the backend for this one column.
- **Blocks point at attachments** with an app URL, `notetaker-file:<id>`, like page links use `notetaker-page:`. BlockNote's `resolveFileUrl` turns it into something the window can load:
  - web: `GET /api/files/<id>` (session cookie, ownership checked like pages)
  - desktop: a custom protocol (`register_asynchronous_uri_scheme_protocol`) that reads the attachment from the space's database, or from the server for remote spaces (device token)
- **Upload** through BlockNote's `uploadFile`: image, file, video and audio blocks, paste and drop.
  - desktop: a command that takes the raw bytes (Tauri v2 raw request body, not a JSON number array)
  - web: `POST /api/files?documentId=…` with the raw body, a size limit, and the usual CSRF header
- **Safety:** files are served with their stored MIME type, `X-Content-Type-Options: nosniff`, and `Content-Disposition: attachment` for anything that isn't a safe image type. SVG and HTML are never shown inline, because they can run scripts.
- **Clean-up:** attachments go with their page when it is deleted forever (FK cascade). Attachments that no page references any more (an image block was removed) are swept when a page is deleted forever, and by a "Clean up unused files" action later.

**Steps (v0.8.0):**
- [x] Migration 8 + entity + `attachment_service` (create, get with ownership check, delete unused), tests on all four backends. Attachments belong to the workspace (not a page), so a copied image block keeps working; the size limit is 15 MB (MariaDB's default packet limit is 16 MB)
- [x] note-server: `POST /api/files?workspaceId=…&name=…` (raw body), `GET /api/files/<id>`, headers above (shared `attachment_service::content_disposition`); HTTP tests
- [x] Desktop: `upload_attachment` (raw IPC body, details in headers) + `notetaker-file` protocol (`files.rs`) for local, database and remote spaces (`RemoteClient::upload`/`download`)
- [x] Editor: `uploadFile` + `resolveFileUrl`; image/file blocks, paste and drop work
- [x] `note-transfer` and `copy_to_remote` copy attachments (`copy_to_remote` re-points `notetaker-file:` links at the uploaded copies)
- [x] Obsidian import: upload the vault's attachments and turn `![[image.png]]`, `![](path)` and `![[file.pdf]]` into image/file blocks. Embeds are matched like Obsidian does: by path, else by file name anywhere in the vault (a note's image can sit in another folder). `![[Other note]]` (embedding a note) becomes a page link block. The report then lists only what is still missing
- [x] Docs: database.md (table, size), self-hosting.md (storage growth, backups)

Not in this phase: image editing and thumbnails. No S3 or other external storage: files stay in the space's database. Only if databases get too big in practice, research an alternative first (for example a files folder next to the database, or a self-hosted S3-compatible store such as [Garage](https://garagehq.deuxfleurs.fr/)).

## Phase 10: iPad and Apple Pencil (web app)

Goal: the web app works well on an iPad saved to the Home Screen, and the Apple Pencil can write and draw in pages.

- [x] Check Scribble (iPadOS handwriting to text) in the editor and page title; it should work in any text field already. Fix anything that blocks it. _(checked on a real iPad in v0.14.0; nothing needed fixing)_
- [x] Home Screen app: a web app manifest (name, icons, `display: standalone`, theme colours), `apple-touch-icon` and the iOS meta tags, so it opens full screen with its own icon. Respect safe areas (`env(safe-area-inset-*)`).
- [x] Touch-friendly layout: a sidebar toggle (`Ctrl+\`, remembered per device); on narrow screens the sidebar slides over the page and closes when a page is picked; bigger tap targets on touch screens, with the selected page's actions always visible.
- [x] Check page drag and drop with touch on a real iPad; add a "Move to…" menu item if it doesn't work. _(works with touch, so no "Move to…" item needed)_
- [x] Drawing block (`/drawing`): a canvas in the page for handwriting and sketches.
  - Pointer Events: the Pencil (`pointerType: "pen"`) draws with pressure; touches are ignored while drawing (palm rejection) and scroll the page instead.
  - Strokes smoothed with `perfect-freehand` (small, MIT); no whiteboard framework.
  - Stored as vector strokes in the block's own JSON (points, pressure, colour, width): sharp at any size, editable, small, synced like any block, no schema change.
  - Tools: pen, eraser, a few colours and widths, undo/redo; the canvas grows taller as you write.
  - Works the same in the desktop app (Windows pen, touch screen) and with a mouse.
  - Third-party styluses: a pen that reports no pressure (the same value on every point) gets simulated pressure like a mouse (v0.14.0). A stylus that reports itself as a finger only draws with "Draw with finger" on.
- [x] Tests: stroke data round trip (unit), the block saves and reloads (E2E).
- [x] Check the Pencil by hand on a real iPad (pressure, palm rejection, no page scrolling while writing). _(checked with a third-party stylus, not an Apple Pencil)_

Not in this phase: handwriting recognition (ink to searchable text), shapes and diagrams, PDF annotation.

## Later / stretch

- [ ] Links between pages and backlinks
- [x] Sync across devices _(remote spaces on a note-server, with offline sync on the desktop: Phase 7 and v0.13.0)_
