// Typed wrappers around the Rust commands (apps/desktop/src/commands).
// Note commands always run against one space (`spaceApi(spaceId)`).
// Argument names are camelCase here; Tauri maps them to the Rust snake_case names.
//
// Two transports, chosen at build time:
// - desktop: Tauri `invoke`
// - web (`vite --mode web`): `POST /api/<command>` on note-server, same names and JSON
import { convertFileSrc, invoke as tauriInvoke } from "@tauri-apps/api/core";

export const IS_WEB = import.meta.env.MODE === "web";

/** Fired when the server says the session is gone; the app shows the sign-in screen. */
export const SIGNED_OUT_EVENT = "note-taker:signed-out";

async function post<T>(path: string, args: Record<string, unknown>): Promise<T> {
  const res = await fetch(path, {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json", "X-Requested-With": "note-taker" },
    body: JSON.stringify(args),
  });
  return readResponse<T>(res);
}

async function readResponse<T>(res: Response): Promise<T> {
  const text = await res.text();
  const body = text ? JSON.parse(text) : undefined;
  if (!res.ok) {
    if (res.status === 401 && body?.kind === "unauthenticated") window.dispatchEvent(new Event(SIGNED_OUT_EVENT));
    throw body ?? { kind: "internal", message: `Server error ${res.status}` };
  }
  return body as T;
}

function invoke<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  return IS_WEB ? post<T>(`/api/${command}`, args) : tauriInvoke<T>(command, args);
}

export interface User {
  id: string;
  email: string;
  displayName: string;
  isLocal: boolean;
}

export interface Workspace {
  id: string;
  name: string;
}

export interface Doc {
  id: string;
  title: string;
  workspaceId: string;
  parentId: string | null;
  isArchived: boolean;
  /** Position among its siblings (ties: oldest first). */
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
}

export interface StoredBlock {
  id: string;
  blockType: string;
  /** The editor's JSON for this block (including nested children). */
  content: unknown;
}

/** An uploaded image or file; blocks store its `url` (`notetaker-file:<id>`). */
export interface Attachment {
  id: string;
  fileName: string;
  mimeType: string;
  size: number;
  url: string;
}

/** A page found by search, with a bit of its text around the first match. */
export interface SearchResult {
  document: Doc;
  snippet: string;
}

/** How blocks refer to an uploaded file. */
export const FILE_URL_SCHEME = "notetaker-file:";

export interface BlockInput {
  id?: string;
  blockType: string;
  content: unknown;
}

/** Shape of errors returned by commands (see crates/note-core/src/error.rs). */
export interface ApiError {
  kind:
    | "database"
    | "notFound"
    | "unauthenticated"
    | "invalidCredentials"
    | "invalid"
    | "internal"
    | "forbidden"
    | "rateLimited"
    | "conflict"
    | "unreachable";
  message: string;
}

export function errorMessage(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as ApiError).message);
  return String(e);
}

export interface ServerSettings {
  engine: "postgres" | "mariadb";
  host: string;
  port: number;
  database: string;
  username: string;
}

/** A space is stored either in a local SQLite file (`path`) or on a database server (`server`). */
export interface Space {
  id: string;
  name: string;
  /** `#rrggbb` */
  color: string;
  /** Local storage: the space's SQLite file. */
  path?: string | null;
  /** Server storage (the password lives in the OS keychain). */
  server?: ServerSettings | null;
  /** Remote storage: a workspace on a Note Taker server (device token in the OS keychain). */
  remote?: RemoteSettings | null;
}

export interface RemoteSettings {
  url: string;
  email: string;
  workspaceId: string;
}

export interface Device {
  id: string;
  name: string;
  createdAt: string;
  lastUsedAt: string;
}

/** Web: server workspaces are shown as spaces; colours follow their order. */
const WEB_SPACE_COLORS = ["#3b82f6", "#ef4444", "#22c55e", "#f59e0b", "#a855f7", "#ec4899", "#14b8a6", "#64748b"];

async function listWebSpaces(): Promise<Space[]> {
  const workspaces = await invoke<Workspace[]>("list_workspaces", {});
  return workspaces.map((w, i) => ({ id: w.id, name: w.name, color: WEB_SPACE_COLORS[i % WEB_SPACE_COLORS.length] }));
}


/** Spaces: separate sets of notes, each in its own database file (desktop only). */
export const spacesApi = {
  list: () => (IS_WEB ? listWebSpaces() : invoke<Space[]>("list_spaces")),
  /** `path`: an existing notes file to open, or a new file to create; omit for the default location. */
  create: async (name: string, color: string, path: string | null): Promise<Space> => {
    if (!IS_WEB) return invoke<Space>("create_space", { name, color, path });
    // Web: a new space is a new workspace in the account.
    const ws = await invoke<Workspace>("create_workspace", { name });
    return { id: ws.id, name: ws.name, color };
  },
  /** Desktop: name and colour (a remote space's server workspace is renamed too). Web: renames the workspace. */
  update: async (id: string, name: string, color: string): Promise<Space> => {
    if (!IS_WEB) return invoke<Space>("update_space", { id, name, color });
    const ws = await invoke<Workspace>("rename_workspace", { id, name });
    return { id: ws.id, name: ws.name, color };
  },
  /** Desktop: removes the space from the list; its data stays where it is. Web: deletes the workspace and its pages. */
  remove: (id: string) => (IS_WEB ? invoke<void>("delete_workspace", { id }) : invoke<void>("remove_space", { id })),
  /** Copies the file to `path`, verifies it and switches to it; the old file is kept. */
  moveFile: (id: string, path: string) => invoke<Space>("move_space_file", { id, path }),

  /** Reachable with these settings? An empty password with `spaceId` uses that space's saved one. */
  testServer: (settings: ServerSettings, password: string, spaceId: string | null) =>
    invoke<{ databaseExists: boolean }>("test_server_connection", { settings, password, spaceId }),
  /** A space stored on a PostgreSQL/MariaDB server; `createDatabase` creates the database if missing. */
  createServer: (name: string, color: string, settings: ServerSettings, password: string, createDatabase: boolean) =>
    invoke<Space>("create_server_space", { name, color, settings, password, createDatabase }),
  /** Copy a file space into a database on a server, check it, switch; the file is kept. */
  moveToServer: (id: string, settings: ServerSettings, password: string, createDatabase: boolean) =>
    invoke<Space>("move_space_to_server", { id, settings, password, createDatabase }),
  /** Copy a server space into a new local SQLite file, check it, switch; the server database is kept. */
  moveToFile: (id: string, path: string) => invoke<Space>("move_space_to_file", { id, path }),
  /**
   * Sign in to a Note Taker server, copy every page of this file or database-server space into the
   * (empty) server workspace named like the space, check the copy, then switch the space to it.
   * The old file or database is kept.
   */
  moveToRemote: (id: string, url: string, email: string, password: string) =>
    invoke<{ space: Space; copied: { pages: number; blocks: number } }>("move_space_to_remote", {
      id,
      url,
      email,
      password,
    }),
  /** Does a Note Taker server answer at `url`? */
  testRemote: (url: string) => invoke<void>("test_remote_server", { url }),
  /** Sign this device in to a Note Taker server and link the workspace named like the space. */
  createRemote: (name: string, color: string, url: string, email: string, password: string) =>
    invoke<Space>("create_remote_space", { name, color, url, email, password }),
  /** Sign a remote space in again (new device token). */
  updateRemote: (id: string, url: string, email: string, password: string) =>
    invoke<Space>("update_remote_space", { id, url, email, password }),
  /** New connection settings; `password: null` keeps the saved one. */
  updateServer: (id: string, settings: ServerSettings, password: string | null) =>
    invoke<Space>("update_server_space", { id, settings, password }),
};

/** All note commands, bound to one space. */
export function spaceApi(spaceId: string) {
  const call = <T>(command: string, args: Record<string, unknown> = {}) => invoke<T>(command, { spaceId, ...args });
  return {
    getCurrentUser: () => call<User>("get_current_user"),

    listWorkspaces: () => call<Workspace[]>("list_workspaces"),
    createWorkspace: (name: string) => call<Workspace>("create_workspace", { name }),

    listDocuments: (workspaceId: string) => call<Doc[]>("list_documents", { workspaceId }),
    /** Pages (not in the trash) whose title or text contains every word of `query`; best first, at most 30. */
    searchDocuments: (workspaceId: string, query: string) =>
      call<SearchResult[]>("search_documents", { workspaceId, query }),
    getDocument: (id: string) => call<Doc>("get_document", { id }),
    createDocument: (workspaceId: string, title: string, parentId: string | null) =>
      call<Doc>("create_document", { workspaceId, title, parentId }),
    updateDocumentTitle: (id: string, title: string) => call<Doc>("update_document_title", { id, title }),
    /** Archives the page and all nested pages; resolves to the archived IDs. */
    archiveDocument: (id: string) => call<string[]>("archive_document", { id }),
    /** `position`: place among the new siblings (0 = first); omit for last. */
    moveDocument: (id: string, parentId: string | null, position?: number) =>
      call<Doc>("move_document", { id, parentId, position: position ?? null }),

    /** Trash: archived pages, most recently deleted first. */
    listArchivedDocuments: (workspaceId: string) => call<Doc[]>("list_archived_documents", { workspaceId }),
    /** Restores the page and its nested pages; resolves to the restored pages. */
    restoreDocument: (id: string) => call<Doc[]>("restore_document", { id }),
    /** Permanently deletes a trashed page and its nested pages; resolves to the deleted IDs. */
    deleteDocumentPermanently: (id: string) => call<string[]>("delete_document_permanently", { id }),

    getDocumentBlocks: (documentId: string) => call<StoredBlock[]>("get_document_blocks", { documentId }),
    saveDocumentBlocks: (documentId: string, blocks: BlockInput[]) =>
      call<void>("save_document_blocks", { documentId, blocks }),

    /** Store a file in the workspace (max 15 MB); blocks then use its `url`. */
    uploadFile: async (workspaceId: string, file: Blob, fileName: string): Promise<Attachment> => {
      const mimeType = file.type || "application/octet-stream";
      if (IS_WEB) {
        const query = `workspaceId=${encodeURIComponent(workspaceId)}&name=${encodeURIComponent(fileName)}`;
        const res = await fetch(`/api/files?${query}`, {
          method: "POST",
          credentials: "same-origin",
          headers: { "Content-Type": mimeType, "X-Requested-With": "note-taker" },
          body: file,
        });
        return readResponse<Attachment>(res);
      }
      // Raw bytes (not a JSON number array); details in headers.
      return tauriInvoke<Attachment>("upload_attachment", new Uint8Array(await file.arrayBuffer()), {
        headers: {
          "space-id": encodeURIComponent(spaceId),
          "workspace-id": encodeURIComponent(workspaceId),
          "file-name": encodeURIComponent(fileName),
          "mime-type": encodeURIComponent(mimeType),
        },
      });
    },
    /** A URL the window can load for a block's file URL; other URLs are returned unchanged. */
    fileSrc: (url: string): string => {
      if (!url.startsWith(FILE_URL_SCHEME)) return url;
      const id = url.slice(FILE_URL_SCHEME.length);
      return IS_WEB ? `/api/files/${encodeURIComponent(id)}` : convertFileSrc(`${spaceId}/${id}`, "notetaker-file");
    },
  };
}

export type SpaceApi = ReturnType<typeof spaceApi>;

/** Desktop remote spaces: the device's copy and its sync with the server (see apps/desktop/src/sync.rs). */
export interface SyncStatus {
  spaceId: string;
  state: "syncing" | "synced" | "offline" | "signedOut" | "error";
  lastSynced: string | null;
  /** Changes not sent to the server yet. */
  pending: number;
  message: string | null;
  /** Pages the last sync changed here. */
  changedDocuments: string[];
}

export const syncApi = {
  status: (spaceId: string) => tauriInvoke<SyncStatus | null>("get_sync_status", { spaceId }),
  syncNow: (spaceId: string) => tauriInvoke<void>("sync_now", { spaceId }),
  /** Calls `onStatus` after every sync of any remote space; returns a function that stops it. */
  listen: async (onStatus: (status: SyncStatus) => void) =>
    (await import("@tauri-apps/api/event")).listen<SyncStatus>("sync-status", (e) => onStatus(e.payload)),
};

/**
 * Save a file the app made (an export): the browser downloads it; the desktop
 * app asks where to save it. Returns false if the user cancelled.
 */
export async function saveFile(data: Uint8Array<ArrayBuffer>, fileName: string): Promise<boolean> {
  if (IS_WEB) {
    const url = URL.createObjectURL(new Blob([data]));
    const a = document.createElement("a");
    a.href = url;
    a.download = fileName;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
    return true;
  }
  return tauriInvoke<boolean>("save_export", data, {
    headers: { "file-name": encodeURIComponent(fileName) },
  });
}

export interface AuthStatus {
  /** No accounts yet: the first visitor creates one. */
  needsSetup: boolean;
  registrationOpen: boolean;
  user: User | null;
}

/** Sign-in for the web app (note-server). */
/** Web: desktop apps signed in to this account (remote spaces). */
export const devicesApi = {
  list: () => invoke<Device[]>("list_devices", {}),
  revoke: (id: string) => invoke<void>("revoke_device", { id }),
};

export const authApi = {
  status: async (): Promise<AuthStatus> => {
    const res = await fetch("/api/auth/status", { credentials: "same-origin" });
    if (!res.ok) throw { kind: "internal", message: `Server error ${res.status}` };
    return res.json();
  },
  setup: (email: string, displayName: string, password: string) =>
    post<User>("/api/auth/setup", { email, displayName, password }),
  register: (email: string, displayName: string, password: string) =>
    post<User>("/api/auth/register", { email, displayName, password }),
  login: (email: string, password: string) => post<User>("/api/auth/login", { email, password }),
  logout: () => post<void>("/api/auth/logout", {}),
  /** Signs out every other browser session and every device; this browser gets a new session. */
  changePassword: (currentPassword: string, newPassword: string) =>
    post<User>("/api/auth/password", { currentPassword, newPassword }),
};
