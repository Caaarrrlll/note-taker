import { useEffect, useState } from "react";
import { open as openFileDialog, save as saveFileDialog } from "@tauri-apps/plugin-dialog";

import { errorMessage, IS_WEB, spacesApi, type ServerSettings, type Space } from "../api";
import { databaseNameProblem, DEFAULT_PORTS, PasswordInput, ServerFields } from "./ServerFields";

export const SPACE_COLORS = ["#3b82f6", "#ef4444", "#22c55e", "#f59e0b", "#a855f7", "#ec4899", "#14b8a6", "#64748b"];

const DB_FILTERS = [{ name: "Notes database", extensions: ["db", "sqlite"] }];

/** Folders that sync files between machines. Opening one SQLite file from two machines can corrupt it. */
const CLOUD_FOLDER = /onedrive|dropbox|google ?drive|icloud/i;

type Location = { kind: "default" } | { kind: "new" | "existing"; path: string };
type StorageKind = "file" | "server" | "remote";
type RemoteTest = { kind: "idle" } | { kind: "testing" } | { kind: "ok" } | { kind: "failed"; message: string };
type ConnectionTest = { kind: "idle" } | { kind: "testing" } | { kind: "ok"; databaseExists: boolean } | { kind: "failed"; message: string };

interface SpaceDialogProps {
  /** The space being edited; omit to create a new one. */
  space?: Space;
  canRemove: boolean;
  onSaved: (space: Space) => void;
  onRemoved: (id: string) => void;
  onClose: () => void;
}

const sameSettings = (a: ServerSettings, b: ServerSettings) => JSON.stringify(a) === JSON.stringify(b);

/** Create a space, or edit one: name, colour, storage (local file or database server), remove. */
export function SpaceDialog({ space, canRemove, onSaved, onRemoved, onClose }: SpaceDialogProps) {
  const [name, setName] = useState(space?.name ?? "");
  const [color, setColor] = useState(space?.color ?? SPACE_COLORS[1]);
  const [storage, setStorage] = useState<StorageKind>(space?.remote ? "remote" : space?.server ? "server" : "file");
  const [remoteUrl, setRemoteUrl] = useState(space?.remote?.url ?? "");
  const [remoteEmail, setRemoteEmail] = useState(space?.remote?.email ?? "");
  const [remotePassword, setRemotePassword] = useState("");
  const [remoteTest, setRemoteTest] = useState<RemoteTest>({ kind: "idle" });
  const [location, setLocation] = useState<Location>({ kind: "default" });
  const [server, setServer] = useState<ServerSettings>(
    space?.server ?? { engine: "postgres", host: "", port: DEFAULT_PORTS.postgres, database: "", username: "" },
  );
  const [password, setPassword] = useState("");
  const [createDatabase, setCreateDatabase] = useState(true);
  const [test, setTest] = useState<ConnectionTest>({ kind: "idle" });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmRemove, setConfirmRemove] = useState(false);
  // Web: removing deletes the workspace and its pages, so the name must be typed first.
  const [confirmName, setConfirmName] = useState("");
  // Which "Move to …" form is open on an existing file or database-server space.
  const [moving, setMoving] = useState<"server" | "remote" | null>(null);
  const [moveReport, setMoveReport] = useState<string | null>(null);
  const movingToServer = moving === "server";
  const movingToRemote = moving === "remote";

  const isServerSpace = Boolean(space?.server);
  const isRemoteSpace = Boolean(space?.remote);
  const showServerForm = storage === "server" || movingToServer;
  const showRemoteForm = storage === "remote" || movingToRemote;
  // Server storage needs a valid database name before testing or saving (the field explains why).
  const serverBlocked = showServerForm && databaseNameProblem(server.database) !== null;
  const passwordSaved = isServerSpace;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !busy) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy, onClose]);

  const changeServer = (next: ServerSettings) => {
    setServer(next);
    setTest({ kind: "idle" });
  };

  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const fileName = `${(name.trim() || "notes").replace(/[^\w -]+/g, "").trim() || "notes"}.db`;

  const pickNewFile = async () => {
    const path = await saveFileDialog({ defaultPath: fileName, filters: DB_FILTERS });
    if (path) setLocation({ kind: "new", path });
  };

  const pickExistingFile = async () => {
    const path = await openFileDialog({ multiple: false, directory: false, filters: DB_FILTERS });
    if (typeof path === "string") setLocation({ kind: "existing", path });
  };

  const moveFile = () =>
    run(async () => {
      if (!space) return;
      const path = await saveFileDialog({ defaultPath: fileName, filters: DB_FILTERS });
      if (path) onSaved(await spacesApi.moveFile(space.id, path));
    });

  const moveToServer = () =>
    run(async () => {
      if (!space) return;
      const moved = await spacesApi.moveToServer(space.id, server, password, createDatabase);
      setMoving(null);
      setStorage("server");
      setPassword("");
      onSaved(moved);
    });

  const moveToFile = () =>
    run(async () => {
      if (!space) return;
      const path = await saveFileDialog({ defaultPath: fileName, filters: DB_FILTERS });
      if (!path) return;
      const moved = await spacesApi.moveToFile(space.id, path);
      setStorage("file");
      onSaved(moved);
    });

  const moveToRemote = () =>
    run(async () => {
      if (!space) return;
      const { space: moved, copied } = await spacesApi.moveToRemote(space.id, remoteUrl, remoteEmail, remotePassword);
      setMoving(null);
      setStorage("remote");
      setRemotePassword("");
      setMoveReport(`Copied ${copied.pages} pages (${copied.blocks} blocks) to the server.`);
      onSaved(moved);
    });

  const toggleMoving = (target: "server" | "remote") => setMoving((m) => (m === target ? null : target));

  const testRemote = async () => {
    setRemoteTest({ kind: "testing" });
    try {
      await spacesApi.testRemote(remoteUrl);
      setRemoteTest({ kind: "ok" });
    } catch (e) {
      setRemoteTest({ kind: "failed", message: errorMessage(e) });
    }
  };

  const signInAgain = () =>
    run(async () => {
      if (!space) return;
      const saved = await spacesApi.updateRemote(space.id, remoteUrl, remoteEmail, remotePassword);
      setRemotePassword("");
      onSaved(saved);
    });

  const testConnection = async () => {
    setTest({ kind: "testing" });
    try {
      const result = await spacesApi.testServer(server, password, isServerSpace ? space!.id : null);
      setTest({ kind: "ok", databaseExists: result.databaseExists });
    } catch (e) {
      setTest({ kind: "failed", message: errorMessage(e) });
    }
  };

  const submit = () =>
    run(async () => {
      if (space) {
        let saved = await spacesApi.update(space.id, name, color);
        if (isServerSpace && (!sameSettings(server, space.server!) || password)) {
          saved = await spacesApi.updateServer(space.id, server, password || null);
        }
        onSaved(saved);
        onClose();
      } else if (storage === "remote") {
        onSaved(await spacesApi.createRemote(name, color, remoteUrl, remoteEmail, remotePassword));
      } else if (storage === "server") {
        onSaved(await spacesApi.createServer(name, color, server, password, createDatabase));
      } else {
        onSaved(await spacesApi.create(name, color, location.kind === "default" ? null : location.path));
      }
    });

  const shownPath = space ? space.path : location.kind === "default" ? null : location.path;
  const title = space ? "Space settings" : "New space";

  return (
    <div className="overlay" onMouseDown={() => !busy && onClose()}>
      <section className="dialog" role="dialog" aria-modal="true" aria-label={title} onMouseDown={(e) => e.stopPropagation()}>
        <header className="dialog-header">
          <h2>{title}</h2>
          <button className="icon-button" onClick={onClose} disabled={busy} aria-label="Close">
            ×
          </button>
        </header>

        <form
          className="dialog-body"
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <label className="field">
            <span>Name</span>
            <input
              autoFocus
              value={name}
              maxLength={100}
              placeholder="Work, Personal, School…"
              onChange={(e) => setName(e.target.value)}
            />
          </label>

          {!IS_WEB && (
            <>
          <fieldset className="field">
            <legend>Colour</legend>
            <div className="swatches">
              {SPACE_COLORS.map((c) => (
                <button
                  key={c}
                  type="button"
                  className={`swatch${c === color ? " selected" : ""}`}
                  style={{ background: c }}
                  aria-label={`Colour ${c}`}
                  aria-pressed={c === color}
                  onClick={() => setColor(c)}
                />
              ))}
            </div>
          </fieldset>

          <fieldset className="field">
            <legend>Stored in</legend>
            {!space && (
              <div className="segmented" role="radiogroup" aria-label="Storage">
                <button
                  type="button"
                  role="radio"
                  aria-checked={storage === "file"}
                  className={storage === "file" ? "selected" : ""}
                  onClick={() => setStorage("file")}
                >
                  This computer
                </button>
                <button
                  type="button"
                  role="radio"
                  aria-checked={storage === "server"}
                  className={storage === "server" ? "selected" : ""}
                  onClick={() => setStorage("server")}
                >
                  Database server
                </button>
                <button
                  type="button"
                  role="radio"
                  aria-checked={storage === "remote"}
                  className={storage === "remote" ? "selected" : ""}
                  onClick={() => setStorage("remote")}
                >
                  Note Taker server
                </button>
              </div>
            )}

            {storage === "file" ? (
              <>
                {space ? (
                  <div className="row">
                    <button type="button" className="secondary-button" disabled={busy} onClick={moveFile}>
                      Move file…
                    </button>
                    <button
                      type="button"
                      className={`secondary-button${movingToServer ? " selected" : ""}`}
                      disabled={busy}
                      onClick={() => toggleMoving("server")}
                    >
                      Move to database server…
                    </button>
                    <button
                      type="button"
                      className={`secondary-button${movingToRemote ? " selected" : ""}`}
                      disabled={busy}
                      onClick={() => toggleMoving("remote")}
                    >
                      Move to Note Taker server…
                    </button>
                  </div>
                ) : (
                  <div className="row">
                    <button
                      type="button"
                      className={`secondary-button${location.kind === "default" ? " selected" : ""}`}
                      onClick={() => setLocation({ kind: "default" })}
                    >
                      App folder
                    </button>
                    <button
                      type="button"
                      className={`secondary-button${location.kind === "new" ? " selected" : ""}`}
                      onClick={pickNewFile}
                    >
                      New file…
                    </button>
                    <button
                      type="button"
                      className={`secondary-button${location.kind === "existing" ? " selected" : ""}`}
                      onClick={pickExistingFile}
                    >
                      Open existing…
                    </button>
                  </div>
                )}
                <p className="path">{shownPath ?? "The app's data folder (default)"}</p>
                {shownPath && CLOUD_FOLDER.test(shownPath) && (
                  <p className="warning">
                    This looks like a cloud-synced folder. Don't open this space from two computers at the same
                    time: the file can get corrupted.
                  </p>
                )}
                {space && !moving && (
                  <p className="hint">Moving copies the file, checks the copy, then switches. The old file is kept.</p>
                )}
              </>
            ) : null}

            {showServerForm && (
              <>
                <ServerFields
                  settings={server}
                  onChange={changeServer}
                  password={password}
                  onPasswordChange={(p) => {
                    setPassword(p);
                    setTest({ kind: "idle" });
                  }}
                  passwordSaved={passwordSaved}
                />
                <div className="row">
                  <button
                    type="button"
                    className="secondary-button"
                    disabled={busy || test.kind === "testing" || serverBlocked}
                    onClick={testConnection}
                  >
                    {test.kind === "testing" ? "Testing…" : "Test connection"}
                  </button>
                  {test.kind === "ok" && (
                    <span className="test-ok" role="status">
                      {test.databaseExists ? "Connected; the database exists." : "Connected; the database doesn't exist yet."}
                    </span>
                  )}
                </div>
                {test.kind === "failed" && (
                  <p className="form-error" role="alert">
                    {test.message}
                  </p>
                )}
                {(!space || movingToServer) && (
                  <label className="checkbox">
                    <input type="checkbox" checked={createDatabase} onChange={(e) => setCreateDatabase(e.target.checked)} />
                    Create the database if it doesn't exist
                  </label>
                )}
                {movingToServer && (
                  <>
                    <p className="hint">
                      Copies every page into that (empty) database, checks the copy, then switches this space to it.
                      The local file is kept as it is.
                    </p>
                    <div className="row">
                      <button type="button" className="primary-button" disabled={busy || serverBlocked} onClick={moveToServer}>
                        {busy ? "Moving…" : "Copy notes to the server"}
                      </button>
                    </div>
                  </>
                )}
                {isServerSpace && (
                  <>
                    <p className="hint">
                      Changing these points the space at a different server or database; notes are not copied.
                      To take the notes with you, use Move to a local file.
                    </p>
                    <div className="row">
                      <button type="button" className="secondary-button" disabled={busy} onClick={moveToFile}>
                        Move to a local file…
                      </button>
                      <button
                        type="button"
                        className={`secondary-button${movingToRemote ? " selected" : ""}`}
                        disabled={busy}
                        onClick={() => toggleMoving("remote")}
                      >
                        Move to Note Taker server…
                      </button>
                    </div>
                  </>
                )}
              </>
            )}

            {showRemoteForm && (
              <div className="server-fields">
                <label className="field">
                  <span>Server address</span>
                  <input
                    value={remoteUrl}
                    placeholder="https://<domain>"
                    spellCheck={false}
                    autoComplete="url"
                    onChange={(e) => {
                      setRemoteUrl(e.target.value);
                      setRemoteTest({ kind: "idle" });
                    }}
                  />
                </label>
                <div className="field-row">
                  <label className="field grow">
                    <span>Email</span>
                    <input
                      type="email"
                      value={remoteEmail}
                      autoComplete="username"
                      onChange={(e) => setRemoteEmail(e.target.value)}
                    />
                  </label>
                  <label className="field grow">
                    <span>Password</span>
                    <PasswordInput
                      value={remotePassword}
                      onChange={setRemotePassword}
                      autoComplete="current-password"
                      placeholder={isRemoteSpace ? "Only to sign in again" : ""}
                    />
                  </label>
                </div>
                <div className="row">
                  <button
                    type="button"
                    className="secondary-button"
                    disabled={busy || remoteTest.kind === "testing" || !remoteUrl.trim()}
                    onClick={testRemote}
                  >
                    {remoteTest.kind === "testing" ? "Testing…" : "Test connection"}
                  </button>
                  {remoteTest.kind === "ok" && (
                    <span className="test-ok" role="status">
                      A Note Taker server answers at this address.
                    </span>
                  )}
                  {isRemoteSpace && (
                    <button
                      type="button"
                      className="secondary-button"
                      disabled={busy || !remotePassword}
                      onClick={signInAgain}
                    >
                      Sign in again
                    </button>
                  )}
                </div>
                {remoteTest.kind === "failed" && (
                  <p className="form-error" role="alert">
                    {remoteTest.message}
                  </p>
                )}
                {movingToRemote ? (
                  <>
                    <p className="hint">
                      Signs this computer in, copies every page (with the trash) into the server workspace named like
                      this space, checks the copy, then switches the space to it. That workspace must be empty. The
                      notes here are kept as they are.
                    </p>
                    <div className="row">
                      <button
                        type="button"
                        className="primary-button"
                        disabled={busy || !(remoteUrl.trim() && remoteEmail.trim() && remotePassword)}
                        onClick={moveToRemote}
                      >
                        {busy ? "Moving…" : "Copy notes to the server"}
                      </button>
                    </div>
                  </>
                ) : (
                <p className="hint">
                  {isRemoteSpace
                    ? "Signing in again gives this computer a new device token and removes the old one."
                    : "Use the account you created in the web app. This space shows the server workspace with the same name (created if it doesn't exist). Your password isn't stored: the app keeps a device token in your system's keychain, and you can remove this computer later under Devices in the web app."}
                </p>
                )}
              </div>
            )}

          </fieldset>

            </>
          )}
          {moveReport && (
            <p className="test-ok" role="status">
              {moveReport}
            </p>
          )}
          {error && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}

          <footer className="dialog-footer">
            {space && canRemove && (
              <span className="dialog-footer-start">
                {confirmRemove ? (
                  <>
                    {IS_WEB && (
                      <input
                        aria-label="Type the space's name to confirm"
                        placeholder={space.name}
                        value={confirmName}
                        spellCheck={false}
                        autoComplete="off"
                        onChange={(e) => setConfirmName(e.target.value)}
                      />
                    )}
                    <button
                      type="button"
                      className="danger-button"
                      disabled={busy || (IS_WEB && confirmName.trim() !== space.name)}
                      onClick={() =>
                        run(async () => {
                          await spacesApi.remove(space.id);
                          onRemoved(space.id);
                        })
                      }
                    >
                      Remove space
                    </button>
                    <button
                      type="button"
                      className="text-button"
                      onClick={() => {
                        setConfirmRemove(false);
                        setConfirmName("");
                      }}
                    >
                      Cancel
                    </button>
                  </>
                ) : (
                  <button type="button" className="text-button danger" onClick={() => setConfirmRemove(true)}>
                    Remove…
                  </button>
                )}
              </span>
            )}
            <button type="button" className="text-button" onClick={onClose} disabled={busy}>
              Cancel
            </button>
            <button
              type="submit"
              className="primary-button"
              disabled={busy || !name.trim() || serverBlocked || (!space && storage === "remote" && !(remoteUrl && remoteEmail && remotePassword))}
            >
              {busy ? "Working…" : space ? "Save" : "Create space"}
            </button>
          </footer>
          {space && confirmRemove && (
            <p className={IS_WEB ? "warning" : "hint"}>
              {IS_WEB
                ? "This deletes the space and all its pages, including the trash, from the server. It can't be undone. Type the space's name to confirm."
                : isRemoteSpace
                  ? "The space disappears from this computer and the computer is signed out. The notes stay on the Note Taker server; remove them in the web app."
                  : "The space disappears from the list. Its data stays where it is (the file on disk, or the database on the server) and can be opened again."}
            </p>
          )}
        </form>
      </section>
    </div>
  );
}
