import { useEffect, useState } from "react";

import { authApi, errorMessage } from "../api";
import { PasswordInput } from "./ServerFields";

const MIN_PASSWORD_LENGTH = 8;

/** Web: change the account's password. Signs out every other browser and desktop app. */
export function PasswordDialog({ onClose }: { onClose: () => void }) {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [repeat, setRepeat] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !busy) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy, onClose]);

  const problem =
    next && next.length < MIN_PASSWORD_LENGTH
      ? `Use at least ${MIN_PASSWORD_LENGTH} characters.`
      : repeat && repeat !== next
        ? "The new passwords don't match."
        : null;
  const ready = current && next && repeat === next && !problem;

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      await authApi.changePassword(current, next);
      setDone(true);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="overlay" onMouseDown={() => !busy && onClose()}>
      <section
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Change password"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <header className="dialog-header">
          <h2>Change password</h2>
          <button className="icon-button" onClick={onClose} disabled={busy} aria-label="Close">
            ×
          </button>
        </header>

        {done ? (
          <div className="dialog-body">
            <p className="test-ok" role="status">
              Password changed.
            </p>
            <p className="hint">
              Other browsers and desktop apps were signed out. In the desktop app, open Space settings for each
              Note Taker server space and choose Sign in again.
            </p>
            <footer className="dialog-footer">
              <button type="button" className="primary-button" autoFocus onClick={onClose}>
                Done
              </button>
            </footer>
          </div>
        ) : (
          <form
            className="dialog-body"
            onSubmit={(e) => {
              e.preventDefault();
              if (ready) void submit();
            }}
          >
            <label className="field">
              <span>Current password</span>
              <PasswordInput value={current} onChange={setCurrent} autoComplete="current-password" />
            </label>
            <label className="field">
              <span>New password</span>
              <PasswordInput value={next} onChange={setNext} />
            </label>
            <label className="field">
              <span>Repeat new password</span>
              <PasswordInput value={repeat} onChange={setRepeat} />
            </label>
            {problem && (
              <p className="field-warning" role="alert">
                {problem}
              </p>
            )}
            <p className="hint">
              Changing it signs out every other browser and every desktop app signed in to this account.
            </p>
            {error && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}
            <footer className="dialog-footer">
              <button type="button" className="text-button" onClick={onClose} disabled={busy}>
                Cancel
              </button>
              <button type="submit" className="primary-button" disabled={busy || !ready}>
                {busy ? "Changing…" : "Change password"}
              </button>
            </footer>
          </form>
        )}
      </section>
    </div>
  );
}
