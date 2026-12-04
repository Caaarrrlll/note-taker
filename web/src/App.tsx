import { useCallback, useEffect, useState } from "react";

import { errorMessage, IS_WEB, spacesApi, type Space, type User } from "./api";
import { storage } from "./hooks";
import { AuthGate } from "./components/AuthGate";
import { DevicesDialog } from "./components/DevicesDialog";
import { PasswordDialog } from "./components/PasswordDialog";
import { SpaceDialog } from "./components/SpaceDialog";
import { SpaceView } from "./components/SpaceView";
import { UpdateToast } from "./components/UpdateToast";
import { useUpdater } from "./updater";

const ACTIVE_SPACE_KEY = "activeSpaceId";

type Dialog = { kind: "new" } | { kind: "settings"; space: Space } | { kind: "devices" } | { kind: "password" } | null;

export default function App() {
  if (!IS_WEB) return <DesktopApp />;
  return <AuthGate>{(user, signOut) => <Spaces key={user.id} account={{ user, signOut }} />}</AuthGate>;
}

function DesktopApp() {
  const updater = useUpdater();
  return (
    <>
      <Spaces onCheckForUpdates={() => void updater.checkNow(true)} />
      <UpdateToast state={updater.state} onInstall={updater.install} onDismiss={updater.dismiss} />
    </>
  );
}

interface SpacesProps {
  /** Desktop only: manual update check from the menu. */
  onCheckForUpdates?: () => void;
  /** Web only: the signed-in account. */
  account?: { user: User; signOut: () => void };
}

/** Space list, switcher state and space dialogs; the active space renders below. */
function Spaces({ account, onCheckForUpdates }: SpacesProps) {
  const [spaces, setSpaces] = useState<Space[] | null>(null);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [dialog, setDialog] = useState<Dialog>(null);
  // Bumped when a space's settings are saved, so its view reconnects (e.g. after signing in again).
  const [revision, setRevision] = useState(0);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    spacesApi.list().then(
      (list) => {
        setSpaces(list);
        const last = storage.get(ACTIVE_SPACE_KEY);
        setActiveId(list.find((s) => s.id === last)?.id ?? list[0]?.id ?? null);
      },
      (e) => setError(errorMessage(e)),
    );
  }, []);

  const switchTo = useCallback((id: string) => {
    setActiveId(id);
    storage.set(ACTIVE_SPACE_KEY, id);
  }, []);

  // Ctrl+1 … Ctrl+9 switch spaces.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.shiftKey || e.metaKey) return;
      const index = Number(e.key) - 1;
      const space = spaces?.[index];
      if (Number.isInteger(index) && space) {
        e.preventDefault();
        switchTo(space.id);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [spaces, switchTo]);

  const active = spaces?.find((s) => s.id === activeId) ?? null;

  if (error) {
    return (
      <div className="empty-state" role="alert">
        <p>Couldn't load your spaces: {error}</p>
      </div>
    );
  }
  if (!spaces || !active) return null;

  const saved = (space: Space) => {
    setSpaces((prev) => {
      const list = prev ?? [];
      return list.some((s) => s.id === space.id) ? list.map((s) => (s.id === space.id ? space : s)) : [...list, space];
    });
    if (dialog?.kind === "new") {
      switchTo(space.id);
      setDialog(null);
    } else if (dialog?.kind === "settings") {
      setDialog({ kind: "settings", space });
      setRevision((r) => r + 1);
    }
  };

  const removed = (id: string) => {
    const remaining = spaces.filter((s) => s.id !== id);
    setSpaces(remaining);
    if (id === activeId && remaining[0]) switchTo(remaining[0].id);
    setDialog(null);
  };

  return (
    <>
      <SpaceView
        // Remount per space: pending saves flush, then the new space loads.
        // Storage and a revision counter are part of the key, so a moved file, new
        // connection settings or a fresh sign-in reconnect cleanly.
        key={`${active.id}:${revision}:${active.path ?? JSON.stringify(active.server ?? active.remote)}`}
        space={active}
        spaceMenu={{
          spaces,
          active,
          onSwitch: switchTo,
          ...(account
            ? {
                // Web: spaces are the account's workspaces on the server.
                onNew: () => setDialog({ kind: "new" }),
                onSettings: () => setDialog({ kind: "settings", space: active }),
                onDevices: () => setDialog({ kind: "devices" }),
                onPassword: () => setDialog({ kind: "password" }),
                account: { label: account.user.email, onSignOut: account.signOut },
              }
            : {
                onNew: () => setDialog({ kind: "new" }),
                onSettings: () => setDialog({ kind: "settings", space: active }),
                onCheckForUpdates,
              }),
        }}
      />
      {dialog?.kind === "devices" && <DevicesDialog onClose={() => setDialog(null)} />}
      {dialog?.kind === "password" && <PasswordDialog onClose={() => setDialog(null)} />}
      {(dialog?.kind === "new" || dialog?.kind === "settings") && (
        <SpaceDialog
          space={dialog.kind === "settings" ? dialog.space : undefined}
          canRemove={spaces.length > 1}
          onSaved={saved}
          onRemoved={removed}
          onClose={() => setDialog(null)}
        />
      )}
    </>
  );
}
