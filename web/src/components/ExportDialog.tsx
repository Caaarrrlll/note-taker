import { useEffect, useState } from "react";

import { errorMessage, saveFile, type Doc, type SpaceApi } from "../api";
import { exportSpace, safeName, type ExportResult } from "../markdown/export";

interface ExportDialogProps {
  api: SpaceApi;
  spaceName: string;
  docs: Doc[];
  onClose: () => void;
}

type Phase =
  | { kind: "ready" }
  | { kind: "exporting"; done: number; total: number }
  | { kind: "done"; result: ExportResult; saved: boolean }
  | { kind: "failed"; message: string };

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

/** Export the space's pages as a zip of Markdown files. */
export function ExportDialog({ api, spaceName, docs, onClose }: ExportDialogProps) {
  const [phase, setPhase] = useState<Phase>({ kind: "ready" });
  const busy = phase.kind === "exporting";

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !busy) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy, onClose]);

  const start = async () => {
    setPhase({ kind: "exporting", done: 0, total: docs.length });
    try {
      const result = await exportSpace(api, docs, (done, total) => setPhase({ kind: "exporting", done, total }));
      const saved = await saveFile(result.zip as Uint8Array<ArrayBuffer>, `${safeName(spaceName)}.zip`);
      setPhase({ kind: "done", result, saved });
    } catch (e) {
      setPhase({ kind: "failed", message: errorMessage(e) });
    }
  };

  return (
    <div className="overlay" onMouseDown={() => !busy && onClose()}>
      <section
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Export as Markdown"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <header className="dialog-header">
          <h2>Export as Markdown</h2>
          <button className="icon-button" onClick={onClose} disabled={busy} aria-label="Close">
            ×
          </button>
        </header>

        <div className="dialog-body">
          {phase.kind === "done" ? (
            <>
              <p className="test-ok" role="status">
                {phase.saved
                  ? `Exported ${plural(phase.result.pages, "page")} and ${plural(phase.result.files, "file")}.`
                  : "Not saved."}
              </p>
              {phase.result.failed.length > 0 && (
                <details>
                  <summary>{plural(phase.result.failed.length, "file")} couldn't be read and were left out</summary>
                  <ul className="import-list">
                    {phase.result.failed.map((f, i) => (
                      <li key={i}>
                        {f.name}: {f.message}
                      </li>
                    ))}
                  </ul>
                </details>
              )}
            </>
          ) : (
            <>
              <p className="hint">
                Saves the {plural(docs.length, "page")} of <strong>{spaceName}</strong> (not the trash) as Markdown
                files in a zip. Subpages go in a folder named after their page, links between pages keep working, and
                images, files and drawings go in <code>attachments/</code>. Import from Obsidian reads it back.
              </p>
              {phase.kind === "exporting" && (
                <p className="test-ok" role="status">
                  Exporting… {phase.done} of {phase.total} pages
                </p>
              )}
              {phase.kind === "failed" && (
                <p className="form-error" role="alert">
                  Export failed: {phase.message}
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
                <button type="button" className="primary-button" disabled={busy || !docs.length} onClick={start}>
                  {busy ? "Exporting…" : "Export"}
                </button>
              </>
            )}
          </footer>
        </div>
      </section>
    </div>
  );
}
