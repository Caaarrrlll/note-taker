# Note Taker

A block-based notes app in the style of Notion, for the desktop and the browser. You decide where your notes live: in a file on your computer, in your own database, or on a server you host yourself.

![Note Taker: a page with headings, a checklist and a link to another page, in a tree of nested pages](docs/screenshot.png)

## Features

- **Block editor:** headings, lists, checklists, tables, code, quotes and more. Type `/` for the menu, and `/page` to add a page inside the current one.
- **Nested pages:** a page tree in the sidebar. Drag a page onto another to move it inside, or onto its top or bottom edge to reorder. Links between pages keep working.
- **Search:** `Ctrl+K` finds pages by title and text, with the matching words highlighted.
- **Trash:** deleted pages can be restored, or removed for good.
- **Drawing:** `/drawing` adds a canvas for handwriting and sketches, with pen pressure (Apple Pencil, Windows pens), an eraser, colours and undo.
- **Images and files:** paste, drop or upload them into a page. They're stored with your notes.
- **Markdown export:** save a whole space as Markdown files in a zip, with subpages in folders, working links, and images, files and drawings alongside. Import it back (or into Obsidian) any time.
- **Obsidian import:** pick a vault folder. Notes and folders become pages, `[[links]]` between notes keep working, and the images and files your notes use come along.
- **Works offline:** a space on your Note Taker server is also kept on the computer. Without a network you keep reading and writing; changes go to the server when it's back. If a page was changed in both places, both versions are kept.
- **Spaces:** separate sets of notes, such as Work, Personal and School. Each has its own storage, and `Ctrl+1`–`Ctrl+9` switch between them.
- **Autosave:** every change saves on its own, and pending saves finish before the window closes.
- **Tablet and phone:** save the web app to the Home Screen on an iPad or iPhone and it opens full screen with its own icon. `Ctrl+\` hides the sidebar; on narrow screens it slides over the page.
- **Light and dark theme:** follows your system, or pick one in the space menu.
- **Updates itself:** the desktop app checks for new versions and installs them when you agree.

## Where your notes live

Storage is chosen per space, and any mix works:

| Storage | Setup | Good for |
|---|---|---|
| **This computer** (SQLite file) | None. This is the default. | Notes that should stay on one machine |
| **Database server** (PostgreSQL or MariaDB/MySQL) | An existing database server on your network | Several of your own computers on one network |
| **Note Taker server** (self-hosted web app) | Run the container ([self-hosting](docs/self-hosting.md)) | Notes in the browser and on every device, over plain HTTPS |

A space can move between these at any time. Space settings offers **Move to database server…**, **Move to a local file…** and **Move to Note Taker server…**. Each one copies the notes, checks the copy, then switches over, and the old copy is kept.

## Install

### Desktop app

Download the latest version from the [releases page](https://github.com/Caaarrrlll/note-taker/releases/latest):

| System | File |
|---|---|
| Windows | `…_x64-setup.exe` (or the `.msi`) |
| Windows, no install | `…_x64-portable.zip`: unzip and run `Note Taker.exe` (doesn't update itself) |
| Linux, any distribution | `….AppImage` (updates itself) |
| Debian / Ubuntu | `….deb` |
| Fedora / openSUSE | `….rpm` |

Builds aren't code-signed yet, so Windows SmartScreen may warn the first time. Choose **More info → Run anyway**. macOS builds aren't available yet.

### Web app (self-hosted)

```sh
docker run -d \
    --name note-taker \
    -p 8080:8080 \
    -v note-taker-data:/data \
    ghcr.io/caaarrrlll/note-taker:latest
```

Open the address in a browser and create the first account. For HTTPS behind a reverse proxy, Unraid, PostgreSQL/MariaDB and backups, see [docs/self-hosting.md](docs/self-hosting.md).

The desktop app can use the same server: choose **New space → Note Taker server**, then sign in. The desktop app only ever talks HTTPS to the server and never connects to the database, so the database can stay private.

## Building from source

Requirements:
- Rust (stable)
- Node.js
- `cargo install tauri-cli cargo-make`

You don't need a database server.

```sh
npm install          # once
cargo make dev       # desktop app in development mode
cargo make test      # backend tests
cargo make bundle    # installers for this system, in target/release/bundle/
cargo make server    # the web server on :8080 (run `cargo make build-web` first)
```

[AGENTS.md](AGENTS.md) describes the code layout and conventions, and [ROADMAP.md](ROADMAP.md) has the plan and what's done.

## Documentation

- [Self-hosting the web app](docs/self-hosting.md)
- [Databases: tables, storage options and moving notes](docs/database.md)
- [Releasing](docs/releasing.md)

## License

[GPL-3.0-or-later](LICENSE)
