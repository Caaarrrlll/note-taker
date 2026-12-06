import { useEffect, useMemo, useState } from "react";

import type { Doc, Space, SyncStatus } from "../api";
import { setThemeChoice, useThemeChoice, type ThemeChoice } from "../hooks";

const NEXT_THEME: Record<ThemeChoice, ThemeChoice> = { system: "light", light: "dark", dark: "system" };
const THEME_LABEL: Record<ThemeChoice, string> = { system: "System", light: "Light", dark: "Dark" };

/** What the space switcher at the top of the sidebar needs. */
export interface SpaceMenu {
  spaces: Space[];
  active: Space;
  onSwitch: (id: string) => void;
  /** Desktop only: create and manage spaces. */
  onNew?: () => void;
  onSettings?: () => void;
  /** Web only: desktop apps signed in to this account. */
  onDevices?: () => void;
  /** Web only: change the account's password. */
  onPassword?: () => void;
  /** Import an Obsidian vault into this space. */
  onImport?: () => void;
  /** Export this space as Markdown files. */
  onExport?: () => void;
  /** The keyboard shortcut list. */
  onShortcuts?: () => void;
  /** Desktop only: look for a new version now. */
  onCheckForUpdates?: () => void;
  /** Web only: the signed-in account and sign-out. */
  account?: { label: string; onSignOut: () => void };
}

interface SidebarProps {
  spaceMenu: SpaceMenu;
  /** Remote spaces (desktop): sync state, shown above Trash. */
  syncStatus?: SyncStatus | null;
  onSyncNow?: () => void;
  docs: Doc[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  onCreate: (parentId: string | null) => void;
  onArchive: (id: string) => void;
  /** Drag and drop: put page `id` inside `parentId` (null: top level) at `position` (omitted: last). */
  onMove: (id: string, parentId: string | null, position?: number) => void;
  onOpenTrash: () => void;
  onOpenSearch: () => void;
}

/** Where a dragged page would land: before/after/inside a page, or at the end of the top level. */
type DropTarget = { id: string; where: "before" | "after" | "inside" } | "top" | null;

export function Sidebar({
  spaceMenu,
  docs,
  selectedId,
  onSelect,
  onCreate,
  onArchive,
  onMove,
  onOpenTrash,
  onOpenSearch,
  syncStatus,
  onSyncNow,
}: SidebarProps) {
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [dragId, setDragId] = useState<string | null>(null);
  const [dropTarget, setDropTarget] = useState<DropTarget>(null);

  const { roots, children, byId } = useMemo(() => {
    const byId = new Map(docs.map((d) => [d.id, d]));
    const children = new Map<string, Doc[]>();
    const roots: Doc[] = [];
    for (const d of docs) {
      // A parent that isn't in the list (shouldn't happen) is treated as top level.
      if (d.parentId && byId.has(d.parentId)) {
        const list = children.get(d.parentId) ?? [];
        list.push(d);
        children.set(d.parentId, list);
      } else {
        roots.push(d);
      }
    }
    return { roots, children, byId };
  }, [docs]);

  // Reveal the selected page by expanding its ancestors.
  useEffect(() => {
    if (!selectedId) return;
    const ancestors: string[] = [];
    let parent = byId.get(selectedId)?.parentId;
    while (parent && byId.has(parent) && !ancestors.includes(parent)) {
      ancestors.push(parent);
      parent = byId.get(parent)?.parentId;
    }
    if (ancestors.length) setExpanded((prev) => new Set([...prev, ...ancestors]));
  }, [selectedId, byId]);

  /** Is `targetId` the dragged page or inside it? Then nothing can be dropped there. */
  const inDragged = (targetId: string) => {
    let cursor: string | null | undefined = targetId;
    while (cursor) {
      if (cursor === dragId) return true;
      cursor = byId.get(cursor)?.parentId;
    }
    return false;
  };

  /** Where a drop at this height of a row lands: top quarter before, bottom quarter after, else inside. */
  const dropAt = (e: React.DragEvent, doc: Doc): DropTarget => {
    if (!dragId || inDragged(doc.id)) return null;
    const rect = e.currentTarget.getBoundingClientRect();
    const y = (e.clientY - rect.top) / rect.height;
    if (y < 0.25) return { id: doc.id, where: "before" };
    if (y > 0.75) return { id: doc.id, where: "after" };
    // Inside: not where it already is.
    return byId.get(dragId)?.parentId === doc.id ? null : { id: doc.id, where: "inside" };
  };
  const draggedIsNested = Boolean(dragId && byId.get(dragId)?.parentId);

  const endDrag = () => {
    setDragId(null);
    setDropTarget(null);
  };

  const drop = (target: DropTarget) => {
    if (!dragId || !target) {
      // Nothing to do (e.g. dropped onto itself).
    } else if (target === "top") {
      onMove(dragId, null);
    } else if (target.where === "inside") {
      onMove(dragId, target.id);
      setExpanded((prev) => new Set(prev).add(target.id));
    } else {
      // Before/after a page: same parent as that page, at its place among the siblings.
      const parentId = byId.get(target.id)?.parentId ?? null;
      const siblings = (parentId ? (children.get(parentId) ?? []) : roots).filter((d) => d.id !== dragId);
      const index = siblings.findIndex((d) => d.id === target.id);
      onMove(dragId, parentId, index + (target.where === "after" ? 1 : 0));
    }
    endDrag();
  };

  const toggle = (id: string) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const renderItem = (doc: Doc, depth: number) => {
    const kids = children.get(doc.id) ?? [];
    const isOpen = expanded.has(doc.id);
    return (
      <li key={doc.id}>
        <div
          className={`tree-row${doc.id === selectedId ? " selected" : ""}${
            dropTarget !== "top" && dropTarget?.id === doc.id ? ` drop-${dropTarget.where}` : ""
          }${dragId === doc.id ? " dragging" : ""}`}
          style={{ paddingLeft: 8 + depth * 14 }}
          onClick={() => onSelect(doc.id)}
          draggable
          onDragStart={(e) => {
            e.dataTransfer.effectAllowed = "move";
            e.dataTransfer.setData("text/plain", doc.title || "Untitled");
            setDragId(doc.id);
          }}
          onDragEnd={endDrag}
          onDragOver={(e) => {
            const target = dropAt(e, doc);
            if (!target) return;
            e.preventDefault();
            e.dataTransfer.dropEffect = "move";
            setDropTarget(target);
          }}
          onDragLeave={() => setDropTarget((t) => (t !== "top" && t?.id === doc.id ? null : t))}
          onDrop={(e) => {
            e.preventDefault();
            drop(dropAt(e, doc));
          }}
        >
          <button
            className={`icon-button chevron${isOpen ? " open" : ""}${kids.length ? "" : " empty"}`}
            onClick={(e) => {
              e.stopPropagation();
              toggle(doc.id);
            }}
            aria-label={isOpen ? "Collapse" : "Expand"}
          >
            <ChevronIcon />
          </button>
          <span className={`tree-title${doc.title ? "" : " placeholder"}`}>{doc.title || "Untitled"}</span>
          <span className="row-actions">
            <button
              className="icon-button"
              title="Move to trash"
              aria-label="Move to trash"
              onClick={(e) => {
                e.stopPropagation();
                onArchive(doc.id);
              }}
            >
              <TrashIcon />
            </button>
            <button
              className="icon-button"
              title="Add a page inside"
              aria-label="Add a page inside"
              onClick={(e) => {
                e.stopPropagation();
                setExpanded((prev) => new Set(prev).add(doc.id));
                onCreate(doc.id);
              }}
            >
              <PlusIcon />
            </button>
          </span>
        </div>
        {isOpen && kids.length > 0 && <ul className="tree">{kids.map((k) => renderItem(k, depth + 1))}</ul>}
      </li>
    );
  };

  return (
    <nav className="sidebar">
      <SpaceSwitcher menu={spaceMenu} />
      <button className="new-page-button search-button" onClick={onOpenSearch}>
        <SearchIcon /> Search <kbd>Ctrl+K</kbd>
      </button>
      <ul className="tree">{roots.map((d) => renderItem(d, 0))}</ul>
      {draggedIsNested ? (
        <div
          className={`top-level-drop${dropTarget === "top" ? " drop-target" : ""}`}
          onDragOver={(e) => {
            e.preventDefault();
            e.dataTransfer.dropEffect = "move";
            setDropTarget("top");
          }}
          onDragLeave={() => setDropTarget((t) => (t === "top" ? null : t))}
          onDrop={(e) => {
            e.preventDefault();
            drop("top");
          }}
        >
          Drop here to move to the top level
        </div>
      ) : (
        <button className="new-page-button" onClick={() => onCreate(null)}>
          <PlusIcon /> New page
        </button>
      )}
      <div className="sidebar-footer">
        {syncStatus && <SyncLine status={syncStatus} onSyncNow={onSyncNow} />}
        <button className="new-page-button" onClick={onOpenTrash}>
          <TrashIcon /> Trash
        </button>
      </div>
    </nav>
  );
}

const time = (iso: string | null) =>
  iso ? new Date(iso).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : null;

/** "Synced 21:05", "Offline · 3 changes waiting", …; click to sync now. */
function SyncLine({ status, onSyncNow }: { status: SyncStatus; onSyncNow?: () => void }) {
  const last = time(status.lastSynced);
  const waiting = status.pending ? ` · ${status.pending} change${status.pending === 1 ? "" : "s"} waiting` : "";
  const text = {
    syncing: "Syncing…",
    synced: last ? `Synced ${last}` : "Synced",
    offline: `Offline${last ? `, last synced ${last}` : ""}`,
    signedOut: "Signed out: open Space settings to sign in",
    error: "Sync problem",
  }[status.state];
  return (
    <button
      className={`sync-line ${status.state}`}
      onClick={onSyncNow}
      title={`${status.message ?? "Notes are kept on this computer and synced with the server."} Click to sync now.`}
    >
      <span className="sync-dot" aria-hidden="true" />
      {text}
      {waiting}
    </button>
  );
}

function SpaceSwitcher({ menu }: { menu: SpaceMenu }) {
  const [open, setOpen] = useState(false);
  const theme = useThemeChoice();

  // Close the menu on any outside click.
  useEffect(() => {
    if (!open) return;
    const close = () => setOpen(false);
    window.addEventListener("click", close);
    return () => window.removeEventListener("click", close);
  }, [open]);

  const choose = (action: () => void) => {
    setOpen(false);
    action();
  };

  return (
    <div className="space-switcher">
      <button
        className="space-current"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((o) => !o);
        }}
      >
        <span className="space-dot" style={{ background: menu.active.color }} />
        <span className="space-name">{menu.active.name}</span>
        <ChevronIcon />
      </button>
      {open && (
        <div className="space-menu" role="menu" onClick={(e) => e.stopPropagation()}>
          {menu.spaces.map((space, i) => (
            <button
              key={space.id}
              role="menuitemradio"
              aria-checked={space.id === menu.active.id}
              className={`space-menu-item${space.id === menu.active.id ? " active" : ""}`}
              onClick={() => choose(() => menu.onSwitch(space.id))}
            >
              <span className="space-dot" style={{ background: space.color }} />
              <span className="space-name">{space.name}</span>
              {i < 9 && <kbd>Ctrl+{i + 1}</kbd>}
            </button>
          ))}
          <div className="space-menu-divider" />
          {menu.onNew && (
            <button role="menuitem" className="space-menu-item" onClick={() => choose(menu.onNew!)}>
              <PlusIcon /> New space…
            </button>
          )}
          {menu.onSettings && (
            <button role="menuitem" className="space-menu-item" onClick={() => choose(menu.onSettings!)}>
              <GearIcon /> Space settings…
            </button>
          )}
          <button
            role="menuitem"
            className="space-menu-item"
            title="Switch between System, Light and Dark (this device only)"
            // Stays open so the next click cycles on.
            onClick={() => setThemeChoice(NEXT_THEME[theme])}
          >
            <ThemeIcon /> Theme: {THEME_LABEL[theme]}
          </button>
          {menu.onImport && (
            <button role="menuitem" className="space-menu-item" onClick={() => choose(menu.onImport!)}>
              <ImportIcon /> Import from Obsidian…
            </button>
          )}
          {menu.onExport && (
            <button role="menuitem" className="space-menu-item" onClick={() => choose(menu.onExport!)}>
              <ExportIcon /> Export as Markdown…
            </button>
          )}
          {menu.onShortcuts && (
            <button role="menuitem" className="space-menu-item" onClick={() => choose(menu.onShortcuts!)}>
              Keyboard shortcuts
            </button>
          )}
          {menu.onCheckForUpdates && (
            <button role="menuitem" className="space-menu-item" onClick={() => choose(menu.onCheckForUpdates!)}>
              <DownloadIcon /> Check for updates…
            </button>
          )}
          {menu.onDevices && (
            <button role="menuitem" className="space-menu-item" onClick={() => choose(menu.onDevices!)}>
              Devices…
            </button>
          )}
          {menu.onPassword && (
            <button role="menuitem" className="space-menu-item" onClick={() => choose(menu.onPassword!)}>
              Change password…
            </button>
          )}
          {menu.account && (
            <>
              <div className="space-menu-account">{menu.account.label}</div>
              <button role="menuitem" className="space-menu-item" onClick={() => choose(menu.account!.onSignOut)}>
                Sign out
              </button>
            </>
          )}
        </div>
      )}
    </div>
  );
}

const iconProps ={ width: 14, height: 14, viewBox: "0 0 16 16", fill: "none", stroke: "currentColor", strokeWidth: 1.6 };

function ChevronIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <path d="M6 4l4 4-4 4" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

function PlusIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <path d="M8 3v10M3 8h10" strokeLinecap="round" />
    </svg>
  );
}

function SearchIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <circle cx="7" cy="7" r="4.2" />
      <path d="M10.2 10.2L13.5 13.5" strokeLinecap="round" />
    </svg>
  );
}

export function SidebarIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <rect x="2.5" y="3" width="11" height="10" rx="1.5" />
      <path d="M6.5 3v10" />
    </svg>
  );
}

export function TrashIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

function GearIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <circle cx="8" cy="8" r="2.2" />
      <path
        d="M8 1.8v1.6M8 12.6v1.6M1.8 8h1.6M12.6 8h1.6M3.6 3.6l1.1 1.1M11.3 11.3l1.1 1.1M3.6 12.4l1.1-1.1M11.3 4.7l1.1-1.1"
        strokeLinecap="round"
      />
    </svg>
  );
}

function ImportIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <path d="M8 2.5v7M5 6.5L8 9.5l3-3M3 11v2.5h10V11" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

function ThemeIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <circle cx="8" cy="8" r="5.5" />
      <path d="M8 2.5a5.5 5.5 0 0 1 0 11z" fill="currentColor" stroke="none" />
    </svg>
  );
}

function ExportIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <path d="M8 10.5v-8M4.5 6L8 2.5 11.5 6M3 13.5h10" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

function DownloadIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <path d="M8 2.5v8M4.5 7.5L8 11l3.5-3.5M3 13.5h10" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}
