import type { UpdateState } from "../updater";
import type { Update } from "@tauri-apps/plugin-updater";

interface UpdateToastProps {
  state: UpdateState;
  onInstall: (update: Update) => void;
  onDismiss: () => void;
}

/** Bottom-corner notice for update checks and installs (desktop). */
export function UpdateToast({ state, onInstall, onDismiss }: UpdateToastProps) {
  if (state.kind === "idle") return null;

  return (
    <div className="update-toast" role="status" aria-live="polite">
      {state.kind === "checking" && <span>Checking for updates…</span>}

      {state.kind === "upToDate" && (
        <>
          <span>You're on the latest version ({state.version}).</span>
          <button className="text-button" onClick={onDismiss}>
            OK
          </button>
        </>
      )}

      {state.kind === "available" && (
        <>
          <span>
            Version <strong>{state.update.version}</strong> is available.
          </span>
          <button className="primary-button" onClick={() => onInstall(state.update)}>
            Install and restart
          </button>
          <button className="text-button" onClick={onDismiss}>
            Later
          </button>
        </>
      )}

      {state.kind === "installing" && (
        <span>Downloading update{state.percent !== null ? ` (${state.percent}%)` : "…"}</span>
      )}

      {state.kind === "error" && (
        <>
          <span className="update-error">
            {state.during === "check" ? "Couldn't check for updates" : "Update failed"}: {state.message}
          </span>
          <button className="text-button" onClick={onDismiss}>
            Close
          </button>
        </>
      )}
    </div>
  );
}
