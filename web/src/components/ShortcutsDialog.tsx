import { useEffect } from "react";

import { IS_WEB } from "../api";
import { shortcutList } from "../shortcuts";

/** The keyboard shortcut list (Ctrl+/ or the space menu). */
export function ShortcutsDialog({ onClose }: { onClose: () => void }) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="overlay" onMouseDown={onClose}>
      <section
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Keyboard shortcuts"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <header className="dialog-header">
          <h2>Keyboard shortcuts</h2>
          <button className="icon-button" onClick={onClose} aria-label="Close" autoFocus>
            ×
          </button>
        </header>
        <div className="dialog-body">
          {shortcutList(undefined, !IS_WEB).map((group) => (
            <table key={group.title} className="shortcut-table">
              <caption>{group.title}</caption>
              <tbody>
                {group.rows.map((row) => (
                  <tr key={row.keys}>
                    <td>
                      <kbd>{row.keys}</kbd>
                    </td>
                    <td>{row.what}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ))}
        </div>
      </section>
    </div>
  );
}
