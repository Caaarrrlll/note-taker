import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { errorMessage, IS_WEB, spaceApi, syncApi, type Doc, type Space, type SyncStatus, type Workspace } from "../api";
import { NARROW_QUERY, storage, useMediaQuery } from "../hooks";
import { flushPendingSaves, hasUnsavedEdits } from "../pendingSaves";
import { PagesContext, type PagesContextValue } from "../pagesContext";
import { shortcutFor } from "../shortcuts";
import { ExportDialog } from "./ExportDialog";
import { ImportDialog } from "./ImportDialog";
import { SearchDialog } from "./SearchDialog";
import { ShortcutsDialog } from "./ShortcutsDialog";
import { Sidebar, SidebarIcon, type SpaceMenu } from "./Sidebar";
import { PageView } from "./PageView";
import { Trash } from "./Trash";

const lastPageKey = (spaceId: string) => `lastPageId:${spaceId}`;
const SIDEBAR_HIDDEN_KEY = "sidebarHidden";

/** Sidebar order: manual position, then oldest first. */
const byOrder = (a: Doc, b: Doc) => a.sortOrder - b.sortOrder || Date.parse(a.createdAt) - Date.parse(b.createdAt);

interface SpaceViewProps {
  space: Space;
  /** Space switcher shown at the top of the sidebar. */
  spaceMenu: SpaceMenu;
}

/** One space: its page tree, editor and trash. Remounted when the space changes. */
export function SpaceView({ space, spaceMenu }: SpaceViewProps) {
  const api = useMemo(() => spaceApi(space.id), [space.id]);
  const [workspace, setWorkspace] = useState<Workspace | null>(null);
  const [docs, setDocs] = useState<Doc[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [trashOpen, setTrashOpen] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);

  // Wide screens: the sidebar sits beside the page and can be hidden (saved
  // per device). Narrow screens: it slides over the page when opened and
  // closes again once a page is picked.
  const narrow = useMediaQuery(NARROW_QUERY);
  const [wideHidden, setWideHidden] = useState(() => storage.get(SIDEBAR_HIDDEN_KEY) === "1");
  const [narrowOpen, setNarrowOpen] = useState(false);
  const sidebarShown = narrow ? narrowOpen : !wideHidden;
  const toggleSidebar = useCallback(() => {
    if (narrow) {
      setNarrowOpen((open) => !open);
    } else {
      setWideHidden((hidden) => {
        storage.set(SIDEBAR_HIDDEN_KEY, hidden ? "0" : "1");
        return !hidden;
      });
    }
  }, [narrow]);
  useEffect(() => setNarrowOpen(false), [selectedId]);

  // Back and forward: pages opened before and after the current one.
  const history = useRef<{ back: string[]; forward: string[] }>({ back: [], forward: [] });
  const historyMove = useRef(false);
  const previousId = useRef<string | null>(null);
  useEffect(() => {
    const previous = previousId.current;
    previousId.current = selectedId;
    if (historyMove.current) {
      historyMove.current = false;
    } else if (previous && selectedId && previous !== selectedId) {
      history.current.back.push(previous);
      history.current.forward = [];
    }
  }, [selectedId]);

  const reportError = useCallback((e: unknown) => setError(errorMessage(e)), []);

  // A failed first load (e.g. the database server is unreachable) shows Retry.
  const [loadError, setLoadError] = useState<string | null>(null);

  // Remote spaces (desktop): the copy syncs in the background. After a sync
  // that changed pages, reload the page list, and the open page unless it
  // has edits not saved yet.
  const [syncStatus, setSyncStatus] = useState<SyncStatus | null>(null);
  const [pageReload, setPageReload] = useState(0);
  const selectedRef = useRef(selectedId);
  selectedRef.current = selectedId;
  const isRemote = !IS_WEB && Boolean(space.remote);
  useEffect(() => {
    if (!isRemote || !workspace) return;
    let stop: (() => void) | undefined;
    let active = true;
    void syncApi.status(space.id).then((s) => active && s && setSyncStatus(s));
    void syncApi
      .listen(async (s) => {
        if (s.spaceId !== space.id || !active) return;
        setSyncStatus(s);
        if (!s.changedDocuments.length) return;
        try {
          setDocs(await api.listDocuments(workspace.id));
          const open = selectedRef.current;
          if (open && s.changedDocuments.includes(open) && !hasUnsavedEdits()) setPageReload((n) => n + 1);
        } catch (e) {
          setError(errorMessage(e));
        }
      })
      .then((unlisten) => (active ? (stop = unlisten) : unlisten()));
    return () => {
      active = false;
      stop?.();
    };
  }, [api, isRemote, space.id, workspace]);
  const [signedOut, setSignedOut] = useState(false);
  const [attempt, setAttempt] = useState(0);

  // Initial load: the space's workspace and its pages.
  useEffect(() => {
    (async () => {
      setLoading(true);
      setLoadError(null);
      try {
        // Web spaces are server workspaces (space id = workspace id); a desktop space has one workspace.
        const all = await api.listWorkspaces();
        const ws = all.find((w) => w.id === space.id) ?? all[0];
        if (!ws) throw new Error("No workspace found");
        const list = await api.listDocuments(ws.id);
        setWorkspace(ws);
        setDocs(list);
        const last = storage.get(lastPageKey(space.id));
        setSelectedId(list.find((d) => d.id === last)?.id ?? list[0]?.id ?? null);
      } catch (e) {
        setLoadError(errorMessage(e));
        setSignedOut(Boolean(e && typeof e === "object" && (e as { kind?: string }).kind === "unauthenticated"));
      } finally {
        setLoading(false);
      }
    })();
  }, [api, space.id, attempt]);

  useEffect(() => {
    if (selectedId) storage.set(lastPageKey(space.id), selectedId);
  }, [space.id, selectedId]);

  const createDocument = useCallback(
    async (parentId: string | null): Promise<Doc | null> => {
      if (!workspace) return null;
      try {
        const doc = await api.createDocument(workspace.id, "", parentId);
        setDocs((prev) => [...prev, doc]);
        return doc;
      } catch (e) {
        reportError(e);
        return null;
      }
    },
    [api, workspace, reportError],
  );

  const createPage = useCallback(
    async (parentId: string | null) => {
      const doc = await createDocument(parentId);
      if (doc) setSelectedId(doc.id);
    },
    [createDocument],
  );

  const movePage = useCallback(
    async (id: string, parentId: string | null, position?: number) => {
      if (!workspace) return;
      try {
        await api.moveDocument(id, parentId, position);
        // Siblings were renumbered too: reload the list.
        setDocs(await api.listDocuments(workspace.id));
      } catch (e) {
        reportError(e);
      }
    },
    [api, workspace, reportError],
  );

  const archivePage = useCallback(
    async (id: string) => {
      try {
        const archived = new Set(await api.archiveDocument(id));
        setDocs((prev) => {
          const remaining = prev.filter((d) => !archived.has(d.id));
          setSelectedId((sel) => (sel && archived.has(sel) ? (remaining[0]?.id ?? null) : sel));
          return remaining;
        });
      } catch (e) {
        reportError(e);
      }
    },
    [api, reportError],
  );

  // Put restored pages back into the list (in creation order, like a fresh load).
  const addRestored = useCallback((restored: Doc[]) => {
    const ids = new Set(restored.map((d) => d.id));
    setDocs((prev) => [...prev.filter((d) => !ids.has(d.id)), ...restored].sort(byOrder));
  }, []);

  const restorePage = useCallback(
    async (id: string, opts?: { quiet?: boolean }) => {
      try {
        addRestored(await api.restoreDocument(id));
      } catch (e) {
        if (!opts?.quiet) reportError(e);
      }
    },
    [api, addRestored, reportError],
  );

  // Local title update (PageView persists it); keeps the sidebar in sync while typing.
  const setTitle = useCallback((id: string, title: string) => {
    setDocs((prev) => prev.map((d) => (d.id === id ? { ...d, title } : d)));
  }, []);

  const selected = docs.find((d) => d.id === selectedId) ?? null;

  const pagesContext = useMemo<PagesContextValue>(
    () => ({
      api,
      docsById: new Map(docs.map((d) => [d.id, d])),
      openPage: setSelectedId,
      createSubpage: (parentId) => createDocument(parentId),
      trashPage: archivePage,
      restorePage,
    }),
    [api, docs, createDocument, archivePage, restorePage],
  );

  // Step back or forward, skipping pages that were deleted since.
  const goHistory = useCallback(
    (from: "back" | "forward") => {
      const h = history.current;
      const ids = new Set(docs.map((d) => d.id));
      while (h[from].length) {
        const id = h[from].pop()!;
        if (id === selectedId || !ids.has(id)) continue;
        if (selectedId) h[from === "back" ? "forward" : "back"].push(selectedId);
        historyMove.current = true;
        setSelectedId(id);
        return;
      }
    },
    [docs, selectedId],
  );

  // App shortcuts (shortcuts.ts); they work from inside the editor too.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const action = shortcutFor(e);
      if (!action) return;
      // With a dialog open, only search, save and the shortcut list.
      const dialogOpen = document.querySelector('[role="dialog"]') !== null;
      if (dialogOpen && action !== "search" && action !== "save" && action !== "help") return;
      e.preventDefault();
      e.stopPropagation();
      switch (action) {
        case "search":
          setSearchOpen(true);
          break;
        case "toggleSidebar":
          toggleSidebar();
          break;
        case "newPage":
          void createPage(null);
          break;
        case "back":
        case "forward":
          goHistory(action);
          break;
        case "parent":
          if (selected?.parentId) setSelectedId(selected.parentId);
          break;
        case "rename": {
          const title = document.querySelector<HTMLTextAreaElement>(".page-title");
          title?.focus();
          title?.select();
          break;
        }
        case "save":
          void flushPendingSaves();
          break;
        case "help":
          setShortcutsOpen((open) => !open);
          break;
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [createPage, goHistory, selected, toggleSidebar]);

  return (
    <PagesContext.Provider value={pagesContext}>
      <div className={`app${sidebarShown ? "" : " sidebar-hidden"}${narrow ? " narrow" : ""}`}>
        <Sidebar
          spaceMenu={
            workspace
              ? {
                  ...spaceMenu,
                  onImport: () => setImportOpen(true),
                  onExport: () => setExportOpen(true),
                  onShortcuts: () => setShortcutsOpen(true),
                }
              : { ...spaceMenu, onShortcuts: () => setShortcutsOpen(true) }
          }
          docs={docs}
          selectedId={selectedId}
          onSelect={setSelectedId}
          onCreate={createPage}
          onArchive={archivePage}
          onMove={movePage}
          onOpenTrash={() => setTrashOpen(true)}
          onOpenSearch={() => setSearchOpen(true)}
          syncStatus={syncStatus}
          onSyncNow={() => void syncApi.syncNow(space.id)}
        />
        {narrow && sidebarShown && <div className="sidebar-backdrop" onClick={() => setNarrowOpen(false)} />}
        <main className="main">
          <div className="main-toolbar">
            <button
              className="icon-button sidebar-toggle"
              onClick={toggleSidebar}
              aria-label={sidebarShown ? "Hide sidebar" : "Show sidebar"}
              aria-expanded={sidebarShown}
              title={`${sidebarShown ? "Hide" : "Show"} sidebar (Ctrl+\)`}
            >
              <SidebarIcon />
            </button>
          </div>
          {error && (
            <div className="error-banner" role="alert">
              <span>{error}</span>
              <button className="icon-button" onClick={() => setError(null)} aria-label="Dismiss error">
                ×
              </button>
            </div>
          )}
          {loading ? null : loadError ? (
            <div className="empty-state" role="alert">
              <p>
                Couldn't open <strong>{space.name}</strong>.
              </p>
              <p className="load-error">
                {signedOut && space.remote
                  ? `This computer is signed out of ${space.remote.url} (the device was removed, or the sign-in expired). Open Space settings and sign in again.`
                  : loadError}
              </p>
              <button className="primary-button" onClick={() => setAttempt((n) => n + 1)}>
                Retry
              </button>
            </div>
          ) : selected ? (
            <PageView key={`${selected.id}:${pageReload}`} doc={selected} onTitleChange={setTitle} onError={reportError} />
          ) : (
            <div className="empty-state">
              <p>No pages yet.</p>
              <button className="primary-button" onClick={() => createPage(null)} disabled={!workspace}>
                Create your first page
              </button>
            </div>
          )}
        </main>
        {importOpen && workspace && (
          <ImportDialog
            api={api}
            workspaceId={workspace.id}
            spaceHasPages={docs.length > 0}
            onImported={async (firstPageId) => {
              try {
                setDocs(await api.listDocuments(workspace.id));
                if (firstPageId) setSelectedId(firstPageId);
              } catch (e) {
                reportError(e);
              }
            }}
            onClose={() => setImportOpen(false)}
          />
        )}
        {exportOpen && workspace && (
          <ExportDialog api={api} spaceName={space.name} docs={docs} onClose={() => setExportOpen(false)} />
        )}
        {searchOpen && workspace && (
          <SearchDialog
            api={api}
            workspaceId={workspace.id}
            docs={docs}
            onOpen={setSelectedId}
            onClose={() => setSearchOpen(false)}
          />
        )}
        {shortcutsOpen && <ShortcutsDialog onClose={() => setShortcutsOpen(false)} />}
        {trashOpen && workspace && (
          <Trash
            workspaceId={workspace.id}
            onRestored={(restored, id) => {
              addRestored(restored);
              setSelectedId(id);
              setTrashOpen(false);
            }}
            onClose={() => setTrashOpen(false)}
            onError={reportError}
          />
        )}
      </div>
    </PagesContext.Provider>
  );
}
