# Self-hosting the web app

`note-server` serves the Note Taker web app and its API from one container. Your notes live in SQLite under `/data` by default. You can also point the server at an existing PostgreSQL or MariaDB database.

## Quick start (Docker)

```sh
docker run -d \
    --name note-taker \
    -p 8080:8080 \
    -v note-taker-data:/data \
    ghcr.io/caaarrrlll/note-taker:latest
```

Open `http://<server-ip>:8080/` and create the first account. After that, registration is closed unless you set `REGISTRATION=open`.

The session cookie is marked `Secure`, so over plain HTTP the browser won't send it back. To try the app on your LAN without HTTPS, add `-e COOKIE_SECURE=false`. Don't do this for anything exposed beyond your LAN.

## Unraid

1. Copy [`deploy/unraid/note-taker.xml`](../deploy/unraid/note-taker.xml) to `/boot/config/plugins/dockerMan/templates-user/my-note-taker.xml` on the flash drive.
2. Go to **Docker → Add Container** and choose the **note-taker** template.
3. Check the port and the data path (default `/mnt/user/appdata/note-taker`), then apply.

The template runs the container as `99:100` (Unraid's `nobody:users`), so files in appdata get the usual ownership.

## Configuration

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | empty (SQLite in `/data/notes.db`) | `postgres://USER:PASSWORD@HOST:5432/DB`, `postgresql://…`, `mariadb://USER:PASSWORD@HOST:3306/DB` or `mysql://…`. If the database doesn't exist, the server creates it on start (see `CREATE_DATABASE`); the tables are created too. |
| `CREATE_DATABASE` | `true` | Create the `DATABASE_URL` database when it's missing. Needs a database user with CREATEDB (PostgreSQL) or CREATE (MariaDB) rights; set `false` if you create the database yourself. |
| `REGISTRATION` | `closed` | `open` lets anyone who can reach the server create an account. |
| `COOKIE_SECURE` | `true` | Keep `true` behind HTTPS. Set `false` only for plain-HTTP testing. |
| `SESSION_TTL_DAYS` | `30` | How long a sign-in lasts. |
| `PORT` | `8080` | Port inside the container. |
| `DATA_DIR` | `/data` | Where the SQLite database goes. |

## HTTPS with a reverse proxy

Put the container behind the reverse proxy you already run (SWAG, Nginx Proxy Manager, Traefik, Caddy, …) and forward `https://<domain>/` to `http://<server-ip>:8080/`. Nothing else is needed:
- The app uses relative URLs and one origin.
- No WebSockets.
- Request bodies up to 16 MB, which covers a whole page saved in one request. Raise the proxy's body size limit if it's lower.

The server doesn't use `X-Forwarded-*` headers: login limits are per email address, not per IP, and no URLs are built from the request. There's no "trusted proxy" setting to get wrong.

### Network exposure

- **Publish only the reverse proxy's HTTPS port.** The container port (`8080`) only needs to be reachable by the proxy.
- **Keep the database private.** If you use PostgreSQL or MariaDB, its port stays on the server's private network and is never forwarded or published. Only `note-server` connects to it. Give it its own database user, with rights on its own database only.
- **Clients need only HTTPS.** Browsers, and later the desktop app in remote mode, so they work from networks that block everything else, such as office, hotel or VPN networks.

Security notes:
- **Sign-in:** the session cookie is `HttpOnly`, `SameSite=Lax` and `Secure`. Only a SHA-256 hash of each session token is stored.
- **Login attempts:** 10 failed sign-ins for one email address lock it for 15 minutes.
- **Forged requests:** every API call must carry `X-Requested-With: note-taker`, which other sites can't add to cross-site requests. The server never enables CORS.
- **Users:** each user only sees their own pages.
- **Changing your password:** **Change password…** in the web app's space menu. It signs out every other browser and every desktop app, so a leaked password or a lost laptop is cut off at once. Desktop remote spaces then need **Sign in again**.

## Desktop app: remote spaces

The desktop app can open a space that lives on this server:
1. In the desktop app, open **New space** and choose **Note Taker server**.
2. Enter `https://<domain>` plus the email and password of your web account.

The space shows the workspace with the same name, and creates it if it doesn't exist. In the web app, each workspace is a space in the switcher, so both show the same notes.

- **Device token:** the desktop app stores a device token in the OS keychain, not your password. It sends the token as `Authorization: Bearer …` over HTTPS. Plain HTTP is refused, except to localhost.
- **Revoking:** **Devices…** in the web app's space menu lists signed-in computers. Removing one signs it out at once, and its space shows "signed out" until you choose **Sign in again**.
- **Only HTTPS is needed:** the desktop never talks to the database, so the database can stay private behind the proxy.

### Moving an existing space to the server

A space stored in a local file or on a database server can be moved to the Note Taker server, so it can be reached over the internet:
1. Open **Space settings** for the space and choose **Move to Note Taker server…**.
2. Enter `https://<domain>` plus your web account's email and password, then **Copy notes to the server**.

The app signs this computer in, then copies every page into the server workspace named like the space. That covers nesting, the trash and links between pages. If the workspace doesn't exist yet, the app creates it. The workspace must be empty, so the copy never mixes with existing notes. The app checks the copy by counting pages and blocks, then switches the space to the server. The old file or database is not changed or deleted. Remove it yourself once you're happy.

## Backups

- **SQLite:** back up the `/data` folder. For a consistent copy, stop the container first, or copy `notes.db` together with `notes.db-wal`.
- **PostgreSQL / MariaDB:** use that database's usual dump tools (`pg_dump`, `mariadb-dump`).

Images and files in pages are stored in the database too (at most 15 MB each), so these backups include them. Expect the database to grow with the files people add; files no page uses any more are deleted when a page is deleted forever.

## Updating

Pull the new image and recreate the container. Database migrations run automatically on start.
