import { useCallback, useEffect, useState } from "react";

import { devicesApi, errorMessage, type Device } from "../api";

const relativeTime = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });

function ago(iso: string): string {
  const seconds = (Date.parse(iso) - Date.now()) / 1000;
  const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ["day", 86400],
    ["hour", 3600],
    ["minute", 60],
  ];
  for (const [unit, size] of units) {
    if (Math.abs(seconds) >= size) return relativeTime.format(Math.round(seconds / size), unit);
  }
  return "just now";
}

/** Web: desktop apps signed in to this account. Removing one signs it out at once. */
export function DevicesDialog({ onClose }: { onClose: () => void }) {
  const [devices, setDevices] = useState<Device[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirmingId, setConfirmingId] = useState<string | null>(null);

  const load = useCallback(() => {
    devicesApi.list().then(setDevices, (e) => setError(errorMessage(e)));
  }, []);

  useEffect(load, [load]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const revoke = async (id: string) => {
    try {
      await devicesApi.revoke(id);
      setConfirmingId(null);
      load();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <div className="overlay" onMouseDown={onClose}>
      <section className="trash-panel" role="dialog" aria-modal="true" aria-label="Devices" onMouseDown={(e) => e.stopPropagation()}>
        <header className="trash-header">
          <h2>Devices</h2>
          <button className="icon-button" onClick={onClose} aria-label="Close devices">
            ×
          </button>
        </header>
        {error && (
          <p className="form-error" role="alert" style={{ margin: 12 }}>
            {error}
          </p>
        )}
        {devices === null ? (
          <p className="trash-empty">Loading…</p>
        ) : devices.length === 0 ? (
          <p className="trash-empty">No desktop apps are signed in to this account.</p>
        ) : (
          <ul className="trash-list">
            {devices.map((d) => (
              <li key={d.id} className="trash-row">
                <div className="trash-info">
                  <span className="trash-title">{d.name}</span>
                  <span className="trash-meta">
                    Last used {ago(d.lastUsedAt)} · signed in {ago(d.createdAt)}
                  </span>
                </div>
                {confirmingId === d.id ? (
                  <>
                    <button className="danger-button" onClick={() => revoke(d.id)}>
                      Remove
                    </button>
                    <button className="text-button" onClick={() => setConfirmingId(null)}>
                      Cancel
                    </button>
                  </>
                ) : (
                  <button className="text-button danger" onClick={() => setConfirmingId(d.id)}>
                    Remove…
                  </button>
                )}
              </li>
            ))}
          </ul>
        )}
        <footer className="trash-footer">
          Removing a device signs it out straight away; its notes stay here. It can sign in again with your password.
        </footer>
      </section>
    </div>
  );
}
