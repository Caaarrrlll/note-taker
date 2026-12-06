// App-wide keyboard shortcuts (the editor's own keys are BlockNote's).
//
// Keys are matched on `e.key`, so AltGr characters (Ctrl+Alt on Windows) never
// trigger a shortcut. Ctrl and Cmd both count as the modifier.

export type ShortcutAction =
  | "search"
  | "toggleSidebar"
  | "newPage"
  | "back"
  | "forward"
  | "parent"
  | "rename"
  | "save"
  | "help";

/** The parts of a `KeyboardEvent` a shortcut looks at. */
export interface KeyPress {
  key: string;
  code?: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
}

/** Apple keyboards (also an iPad, which reports itself as a Mac). */
export const IS_APPLE = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.userAgent);

/** The app shortcut for a key press, or null. */
export function shortcutFor(e: KeyPress, apple = IS_APPLE): ShortcutAction | null {
  const mod = e.ctrlKey || e.metaKey;
  const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;

  if (mod && !e.altKey && !e.shiftKey) {
    if (key === "k") return "search";
    if (key === "\\") return "toggleSidebar";
    if (key === "s") return "save";
    if (key === "[") return "back";
    if (key === "]") return "forward";
  }
  // Some layouts need Shift for "/".
  if (mod && !e.altKey && key === "/") return "help";

  // Ctrl+Alt+N (Cmd+Option+N; on a Mac Option changes the character, so the
  // physical key is checked there).
  if (mod && e.altKey && !e.shiftKey && (key === "n" || (apple && e.code === "KeyN"))) return "newPage";

  // Alt+arrows like a browser and Explorer. On Apple keyboards Option+arrows
  // move the text cursor, so there it is Cmd+Option+Up for the parent page.
  const plainAlt = e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey;
  if (!apple && plainAlt) {
    if (key === "ArrowLeft") return "back";
    if (key === "ArrowRight") return "forward";
    if (key === "ArrowUp") return "parent";
  }
  if (apple && e.metaKey && e.altKey && !e.ctrlKey && !e.shiftKey && key === "ArrowUp") return "parent";

  if (key === "F2" && !mod && !e.altKey && !e.shiftKey) return "rename";
  return null;
}

/** One row of the shortcut list. */
export interface ShortcutHelp {
  keys: string;
  what: string;
}

/** Every shortcut, for the "Keyboard shortcuts" dialog. */
export function shortcutList(apple = IS_APPLE, desktop = false): { title: string; rows: ShortcutHelp[] }[] {
  const mod = apple ? "Cmd" : "Ctrl";
  const alt = apple ? "Option" : "Alt";
  return [
    {
      title: "App",
      rows: [
        { keys: `${mod}+K`, what: "Search pages" },
        { keys: `${mod}+${alt}+N`, what: "New page" },
        { keys: apple ? `${mod}+[` : `${alt}+Left or ${mod}+[`, what: "Back to the previous page" },
        { keys: apple ? `${mod}+]` : `${alt}+Right or ${mod}+]`, what: "Forward again" },
        { keys: apple ? `${mod}+${alt}+Up` : `${alt}+Up`, what: "Go to the parent page" },
        { keys: "F2", what: "Rename the page (edit its title)" },
        { keys: `${mod}+S`, what: "Save now (pages also save by themselves)" },
        { keys: `${mod}+\\`, what: "Show or hide the sidebar" },
        ...(desktop ? [{ keys: "Ctrl+1 … Ctrl+9", what: "Switch to space 1 to 9" }] : []),
        { keys: `${mod}+/`, what: "This list" },
      ],
    },
    {
      title: "Editor",
      rows: [
        { keys: "/", what: "Insert a block (headings, lists, tables, drawing, …)" },
        { keys: `${mod}+B, ${mod}+I, ${mod}+U`, what: "Bold, italic, underline" },
        { keys: `${mod}+Z, ${mod}+Shift+Z`, what: "Undo, redo" },
        { keys: "Tab, Shift+Tab", what: "Nest or un-nest a block" },
        { keys: "#, -, 1. or > and Space", what: "At the start of a line: heading, list, numbered list, quote" },
      ],
    },
  ];
}
