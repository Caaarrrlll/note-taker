import { useEffect, useRef, useState } from "react";

import { errorMessage, type SpaceApi } from "../api";
import { findVaultRoot } from "../obsidian/convert";
import { importVault, summarize, type ImportReport, type VaultFile } from "../obsidian/importVault";

interface ImportDialogProps {
  api: SpaceApi;
  workspaceId: string;
  /** The space already has pages: then the import always goes into a new page. */
  spaceHasPages: boolean;
  /** Import finished: reload the page list and open this page. */
  onImported: (firstPageId: string | null) => void;
  onClose: () => void;
}

type Phase =
  | { kind: "choose" }
  | { kind: "importing"; done: number; total: number }
  | { kind: "done"; report: ImportReport }
  | { kind: "failed"; message: string };

/** Import an Obsidian vault (a folder of Markdown notes) into the current space. */
export function ImportDialog({ api, workspaceId, spaceHasPages, onImported, onClose }: ImportDialogProps) {
  const input = useRef<HTMLInputElement>(null);
  const [vault, setVault] = useState<{ name: string; files: VaultFile[] } | null>(null);
  const [intoPage, setIntoPage] = useState(true);
  const [phase, setPhase] = useState<Phase>({ kind: "choose" });
  const busy = phase.kind === "importing";

  // Folder picker (works in the browser and in the desktop window alike).
  useEffect(() => {
    input.current?.setAttribute("webkitdirectory", "");
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !busy) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy, onClose]);

  const choose = (list: FileList | null) => {
    const files = [...(list ?? [])];
    if (!files.length) return;
    // webkitRelativePath is "<chosen folder>/<path inside it>". The vault is the
    // folder holding .obsidian (which may be inside the chosen one), else the chosen folder.
    const paths = files.map((f) => f.webkitRelativePath);
    const root = findVaultRoot(paths) || paths[0].split("/")[0];
    const prefix = `${root}/`;
    setVault({
      name: root.slice(root.lastIndexOf("/") + 1) || "Obsidian vault",
      files: files
        .filter((f) => f.webkitRelativePath.startsWith(prefix))
        .map((f) => ({ path: f.webkitRelativePath.slice(prefix.length), file: f })),
    });
    setPhase({ kind: "choose" });
  };

  const start = async () => {
    if (!vault) return;
    setPhase({ kind: "importing", done: 0, total: 0 });
    try {
      const report = await importVault(api, workspaceId, vault.files, intoPage || spaceHasPages ? vault.name : null, (done, total) =>
        setPhase({ kind: "importing", done, total }),
      );
      setPhase({ kind: "done", report });
      onImported(report.firstPageId);
    } catch (e) {
      setPhase({ kind: "failed", message: errorMessage(e) });
      // Pages created before the error stay; show them.
      onImported(null);
    }
  };

  const summary = vault ? summarize(vault.files) : null;

  return (
    <div className="overlay" onMouseDown={() => !busy && onClose()}>
      <section
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Import from Obsidian"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <header className="dialog-header">
          <h2>Import from Obsidian</h2>
          <button className="icon-button" onClick={onClose} disabled={busy} aria-label="Close">
            ×
          </button>
        </header>

        <div className="dialog-body">
          {phase.kind === "done" ? (
            <ImportResult report={phase.report} />
          ) : (
            <>
              <p className="hint">
                Choose your vault folder. Notes become pages, folders become pages holding their notes, [[links]]
                between notes keep working, and the images and files your notes use come along.
              </p>
              <input
                ref={input}
                type="file"
                multiple
                hidden
                onChange={(e) => {
                  choose(e.target.files);
                  e.target.value = "";
                }}
              />
              <div className="row">
                <button type="button" className="secondary-button" disabled={busy} onClick={() => input.current?.click()}>
                  Choose vault folder…
                </button>
                {vault && <span className="path">{vault.name}</span>}
              </div>
              {summary && (
                <p className="hint">
                  {plural(summary.notes, "note")} in {plural(summary.folders, "folder")}.
                  {summary.skipped > 0 &&
                    ` ${plural(summary.skipped, "other file")}: the ones your notes use are imported (at most 15 MB each).`}
                </p>
              )}
              {vault && !spaceHasPages && (
                <label className="checkbox">
                  <input type="checkbox" checked={intoPage} disabled={busy} onChange={(e) => setIntoPage(e.target.checked)} />
                  Put everything inside a page called "{vault.name}"
                </label>
              )}
              {vault && spaceHasPages && (
                <p className="hint">Everything goes inside a new page called "{vault.name}", so your pages stay as they are.</p>
              )}
              {phase.kind === "importing" && (
                <p className="test-ok" role="status">
                  Importing… {phase.total ? `${phase.done} of ${phase.total} pages` : "reading notes"}
                </p>
              )}
              {phase.kind === "failed" && (
                <p className="form-error" role="alert">
                  Import stopped: {phase.message}. Pages created so far are kept.
                </p>
              )}
            </>
          )}

          <footer className="dialog-footer">
            {phase.kind === "done" ? (
              <button type="button" className="primary-button" autoFocus onClick={onClose}>
                Done
              </button>
            ) : (
              <>
                <button type="button" className="text-button" disabled={busy} onClick={onClose}>
                  Cancel
                </button>
                <button
                  type="button"
                  className="primary-button"
                  disabled={busy || !summary || summary.notes === 0}
                  onClick={start}
                >
                  {busy ? "Importing…" : "Import"}
                </button>
              </>
            )}
          </footer>
        </div>
      </section>
    </div>
  );
}

function ImportResult({ report }: { report: ImportReport }) {
  const count = (list: { targets: string[] }[]) => list.reduce((n, item) => n + item.targets.length, 0);
  return (
    <>
      <p className="test-ok" role="status">
        Imported {plural(report.pages, "page")}.
      </p>
      {report.unresolved.length > 0 && (
        <details>
          <summary>
            {plural(count(report.unresolved), "link")} to notes that aren't in the vault (kept as text)
          </summary>
          <ul className="import-list">
            {report.unresolved.map((item) => (
              <li key={item.note}>
                {item.note}: {item.targets.join(", ")}
              </li>
            ))}
          </ul>
        </details>
      )}
      {report.embeds.length > 0 && (
        <details>
          <summary>{plural(count(report.embeds), "embed points", "embeds point")} to files that aren't in the vault</summary>
          <ul className="import-list">
            {report.embeds.map((item) => (
              <li key={item.note}>
                {item.note}: {item.targets.join(", ")}
              </li>
            ))}
          </ul>
        </details>
      )}
      {report.files > 0 && <p className="hint">{plural(report.files, "image or file", "images and files")} imported.</p>}
      {report.failedFiles.length > 0 && (
        <details open>
          <summary>{plural(report.failedFiles.length, "file")} couldn't be imported</summary>
          <ul className="import-list">
            {report.failedFiles.map((item) => (
              <li key={item.path}>
                {item.path}: {item.message}
              </li>
            ))}
          </ul>
        </details>
      )}
      {report.skippedFiles.length > 0 && (
        <details>
          <summary>{plural(report.skippedFiles.length, "file")} no note uses (skipped)</summary>
          <ul className="import-list">
            {report.skippedFiles.map((path) => (
              <li key={path}>{path}</li>
            ))}
          </ul>
        </details>
      )}
    </>
  );
}

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
