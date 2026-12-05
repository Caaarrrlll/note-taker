// Obsidian vault -> Note Taker pages: the parts that are plain text work, kept
// free of BlockNote and the API so they can be unit tested (convert.test.ts).

/** Link target scheme for links to pages inside the editor (see editorSchema.tsx). */
export const PAGE_LINK_SCHEME = "notetaker-page:";

/** A paragraph that consists of only this marker plus a page ID becomes a "page" block. */
export const PAGE_BLOCK_MARKER = "NOTETAKER-PAGE-BLOCK:";

/** A paragraph of only this marker plus an index into `ConvertedNote.files` becomes an image/file block. */
export const FILE_BLOCK_MARKER = "NOTETAKER-FILE-BLOCK:";

const MAX_TITLE = 255;

/** One page to create: a note, a folder, or a folder with its folder note. */
export interface VaultNode {
  title: string;
  /** Vault path of the note shown on this page; `null` for a folder without a note. */
  notePath: string | null;
  children: VaultNode[];
}

const isHidden = (path: string) => path.split("/").some((part) => part.startsWith("."));
const isNote = (path: string) => /\.md$/i.test(path);
const stripMd = (name: string) => name.replace(/\.md$/i, "");
const baseName = (path: string) => path.slice(path.lastIndexOf("/") + 1);
const dirName = (path: string) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "");
const title = (name: string) => name.slice(0, MAX_TITLE);

/**
 * The vault folder among the chosen files: the shallowest folder holding
 * `.obsidian/` ("" for the top), so picking the folder above a vault still
 * gives vault-relative paths (links like `[[Folder/Note]]` depend on them).
 * `null` when there is no `.obsidian` folder.
 */
export function findVaultRoot(paths: string[]): string | null {
  let root: string | null = null;
  for (const path of paths) {
    const parts = path.split("/");
    const at = parts.indexOf(".obsidian");
    if (at < 0 || at === parts.length - 1) continue;
    const dir = parts.slice(0, at).join("/");
    if (root === null || at < (root ? root.split("/").length : 0)) root = dir;
  }
  return root;
}

/**
 * The page tree for a vault. `paths` are relative to the vault folder, with `/`.
 * Folders become pages holding their notes. A "folder note" (`A.md` next to
 * folder `A`, or `A/A.md` inside it) becomes the folder's own page. Hidden
 * folders (`.obsidian`, `.trash`) are left out; non-Markdown files are skipped.
 * Order: folders first, then by name, as in Obsidian.
 */
export function buildTree(paths: string[]): { roots: VaultNode[]; skipped: string[] } {
  const visible = paths.filter((p) => !isHidden(p));
  const notes = visible.filter(isNote);
  const skipped = visible.filter((p) => !isNote(p));

  const root: VaultNode = { title: "", notePath: null, children: [] };
  const folders = new Map<string, VaultNode>([["", root]]);
  const folder = (dir: string): VaultNode => {
    const existing = folders.get(dir);
    if (existing) return existing;
    const node: VaultNode = { title: title(baseName(dir)), notePath: null, children: [] };
    folders.set(dir, node);
    folder(dirName(dir)).children.push(node);
    return node;
  };
  for (const note of notes) folder(dirName(note));

  for (const note of notes) {
    const dir = dirName(note);
    const name = stripMd(baseName(note));
    const beside = folders.get(dir ? `${dir}/${name}` : name);
    const parent = folders.get(dir)!;
    if (beside && !beside.notePath) {
      beside.notePath = note;
    } else if (dir && parent.title === title(name) && !parent.notePath) {
      parent.notePath = note;
    } else {
      parent.children.push({ title: title(name), notePath: note, children: [] });
    }
  }

  const sort = (nodes: VaultNode[]) => {
    nodes.sort((a, b) => {
      const aFolder = a.children.length > 0 ? 0 : 1;
      const bFolder = b.children.length > 0 ? 0 : 1;
      return aFolder - bFolder || a.title.localeCompare(b.title, undefined, { numeric: true, sensitivity: "base" });
    });
    nodes.forEach((n) => sort(n.children));
  };
  sort(root.children);
  return { roots: root.children, skipped };
}

/** YAML frontmatter, read loosely: `key: value` lines and `- item` lists. */
export function splitFrontmatter(text: string): { body: string; props: [string, string[]][] } {
  const normalized = text.replace(/\r\n?/g, "\n");
  const match = /^---\n([\s\S]*?)\n---[ \t]*(?:\n|$)/.exec(normalized);
  if (!match) return { body: normalized, props: [] };

  const props: [string, string[]][] = [];
  for (const line of match[1].split("\n")) {
    const item = /^\s+-\s+(.*)$/.exec(line);
    const pair = /^([^\s:#][^:]*):\s*(.*)$/.exec(line);
    if (item && props.length) {
      props[props.length - 1][1].push(unquote(item[1]));
    } else if (pair) {
      const value = pair[2].trim();
      // Inline lists: [a, b]
      const values = /^\[(.*)\]$/.test(value)
        ? value.slice(1, -1).split(",").map(unquote).filter(Boolean)
        : value
          ? [unquote(value)]
          : [];
      props.push([pair[1].trim(), values]);
    }
  }
  return { body: normalized.slice(match[0].length), props };
}

const unquote = (s: string) => s.trim().replace(/^(["'])(.*)\1$/, "$2");

/** The note's aliases from its frontmatter (other names a link may use). */
export function aliasesOf(text: string): string[] {
  const aliases = splitFrontmatter(text).props.find(([key]) => /^alias(es)?$/i.test(key));
  return aliases ? aliases[1] : [];
}

/** Find a page for a wikilink target such as `Note`, `Folder/Note` or `Note.md`. */
export type Resolve = (target: string) => string | null;

/**
 * Lookup for wikilink targets: by vault path, by note name, then by alias
 * (case-insensitive, `.md` optional). On duplicate names the first note wins.
 */
export function makeResolver(notes: { path: string; id: string; aliases: string[] }[]): Resolve {
  const byPath = new Map<string, string>();
  const byName = new Map<string, string>();
  const byAlias = new Map<string, string>();
  const add = (map: Map<string, string>, key: string, id: string) => {
    if (!map.has(key)) map.set(key, id);
  };
  for (const note of notes) {
    const path = stripMd(note.path).toLowerCase();
    add(byPath, path, note.id);
    add(byName, baseName(path), note.id);
    note.aliases.forEach((a) => add(byAlias, a.toLowerCase(), note.id));
  }
  return (target) => {
    const key = stripMd(target.trim()).replace(/^\/+/, "").toLowerCase();
    return byPath.get(key) ?? byName.get(key) ?? byAlias.get(key) ?? null;
  };
}

/** Find the vault file (not a note) an embed points at, seen from the note at `notePath`; its vault path. */
export type ResolveFile = (target: string, notePath: string) => string | null;

/**
 * Lookup for embedded files, like Obsidian: the vault path, then the path
 * relative to the note, then the file name anywhere in the vault (shortest
 * path first). Case-insensitive.
 */
export function makeFileResolver(paths: string[]): ResolveFile {
  const byPath = new Map<string, string>();
  const byName = new Map<string, string>();
  const sorted = [...paths].sort((a, b) => a.split("/").length - b.split("/").length || a.localeCompare(b));
  for (const path of sorted) {
    byPath.set(path.toLowerCase(), path);
    if (!byName.has(baseName(path).toLowerCase())) byName.set(baseName(path).toLowerCase(), path);
  }
  return (target, notePath) => {
    const key = target.trim().replace(/^\/+/, "").toLowerCase();
    if (!key) return null;
    const relative = normalizePath(`${dirName(notePath.toLowerCase())}/${key}`);
    return byPath.get(key) ?? byPath.get(relative) ?? byName.get(baseName(key)) ?? null;
  };
}

/** Resolve `.` and `..` segments. */
function normalizePath(path: string): string {
  const out: string[] = [];
  for (const part of path.split("/")) {
    if (part === "..") out.pop();
    else if (part && part !== ".") out.push(part);
  }
  return out.join("/");
}

/** The file path in a Markdown image: `<a b.png>`, `a%20b.png "title"`. */
function markdownSrc(src: string): string {
  const trimmed = src.trim();
  let path = trimmed.startsWith("<") ? trimmed.slice(1).split(">")[0] : trimmed.split(/\s+/)[0];
  path = path.split(/[?#]/)[0];
  try {
    return decodeURIComponent(path);
  } catch {
    return path;
  }
}

export interface ConvertedNote {
  /** Plain Markdown for BlockNote's parser. */
  markdown: string;
  /** Wikilink targets that match no note in the vault (kept as plain text). */
  unresolved: string[];
  /** Embeds and local images whose file isn't in the vault (kept as a short note). */
  skippedEmbeds: string[];
  /** Vault paths of embedded files; `FILE_BLOCK_MARKER<index>` refers to them. */
  files: string[];
}

// [label](path/to/Note.md), not an image and not a web link.
const MD_NOTE_LINK = /(?<!!)\[([^\]]*)\]\((?![a-z][\w+.-]*:)(<[^>]*\.md>|[^)\s]*\.md)(?:#[^)]*)?\)/i;

// [[target#heading^block|alias]]
const WIKILINK = /\[\[([^\]|#^]*)((?:#|\^)[^\]|]*)?(?:\|([^\]]*))?\]\]/g;

/**
 * Turn an Obsidian note into Markdown that BlockNote understands.
 * - frontmatter: dropped from the text; tags and other properties become a line at the top
 * - `[[links]]` alone on a line become "page" blocks; inline ones become links to the page
 * - Markdown links to notes (`[Note](Folder/Note.md)`, relative to the note) do the same
 * - callouts (`> [!note] Title`) become quotes with a bold heading
 * - `![[file.png]]`, `![](file.png)` and `![[file.pdf]]` become file markers (image/file blocks);
 *   `![[Other note]]` becomes a page block; embeds of missing files become a short note
 * - `%%comments%%` are removed and `==highlights==` keep their text
 * Code blocks are left exactly as they are.
 */
export function convertNote(
  text: string,
  resolve: Resolve,
  resolveFile: ResolveFile = () => null,
  notePath = "",
): ConvertedNote {
  const { body, props } = splitFrontmatter(text);
  const unresolved: string[] = [];
  const skippedEmbeds: string[] = [];
  const files: string[] = [];

  const skip = (what: string) => {
    skippedEmbeds.push(what);
    return `*(not imported: ${escapeText(what)})*`;
  };
  // Embeds get a block of their own (blank lines around them).
  const embed = (target: string) => {
    const file = resolveFile(target, notePath);
    if (file) {
      files.push(file);
      return `\n\n${FILE_BLOCK_MARKER}${files.length - 1}\n\n`;
    }
    const page = isNote(target) || !/\.\w{1,5}$/.test(target) ? resolve(target) : null;
    return page ? `\n\n${PAGE_BLOCK_MARKER}${page}\n\n` : skip(target);
  };
  const link = (target: string, anchor: string | undefined, alias: string | undefined, inline: boolean) => {
    const label = alias?.trim() || `${target}${anchor ?? ""}`.trim();
    const id = target.trim() ? resolve(target) : null;
    if (!id) {
      if (target.trim()) unresolved.push(target.trim());
      return escapeText(label);
    }
    return inline ? `[${escapeLabel(label)}](${PAGE_LINK_SCHEME}${id})` : `${PAGE_BLOCK_MARKER}${id}`;
  };

  /** A note for a Markdown link's target (relative to this note, else by path or name). */
  const resolveMarkdown = (src: string) => {
    const target = markdownSrc(src);
    return resolve(normalizePath(`${dirName(notePath)}/${target}`)) ?? resolve(target);
  };

  const lines: string[] = [];
  const header = propsLine(props);
  if (header) lines.push(header, "");

  let fence: string | null = null;
  for (const raw of body.replace(/%%[\s\S]*?%%/g, "").split("\n")) {
    const fenceMatch = /^\s*(```|~~~)/.exec(raw);
    if (fence) {
      lines.push(raw);
      if (fenceMatch && fenceMatch[1] === fence) fence = null;
      continue;
    }
    if (fenceMatch) {
      fence = fenceMatch[1];
      lines.push(raw);
      continue;
    }

    let line = raw;
    // A link on a line of its own: a page block.
    const only = /^\s*\[\[([^\]|#^]*)((?:#|\^)[^\]|]*)?(?:\|([^\]]*))?\]\]\s*$/.exec(line);
    if (only) {
      // Blank lines around it, so Markdown doesn't merge it into a list item or paragraph.
      lines.push("", link(only[1], only[2], only[3], false), "");
      continue;
    }
    const onlyMarkdown = new RegExp(`^\\s*${MD_NOTE_LINK.source}\\s*$`, "i").exec(line);
    const onlyId = onlyMarkdown && resolveMarkdown(onlyMarkdown[2]);
    if (onlyId) {
      lines.push("", `${PAGE_BLOCK_MARKER}${onlyId}`, "");
      continue;
    }
    line = line.replace(/^(\s*(?:>\s*)+)\[!([\w-]+)\][+-]?\s*(.*)$/, (_m, quote: string, kind: string, heading: string) => {
      const name = kind.charAt(0).toUpperCase() + kind.slice(1).toLowerCase();
      return `${quote}**${heading.trim() ? `${name}: ${heading.trim()}` : name}**`;
    });
    line = line.replace(/!\[\[([^\]]*)\]\]/g, (_m, target: string) => embed(target.split("|")[0].split("#")[0].trim()));
    line = line.replace(/!\[([^\]]*)\]\((?!https?:)([^)]*)\)/g, (_m, _alt: string, src: string) => embed(markdownSrc(src)));
    line = line.replace(WIKILINK, (_m, target: string, anchor?: string, alias?: string) => link(target, anchor, alias, true));
    line = line.replace(new RegExp(MD_NOTE_LINK.source, "gi"), (m, label: string, src: string) => {
      const id = resolveMarkdown(src);
      return id ? `[${label}](${PAGE_LINK_SCHEME}${id})` : m;
    });
    line = line.replace(/==([^=\n]+)==/g, "$1");
    lines.push(line);
  }
  return { markdown: lines.join("\n").trim(), unresolved, skippedEmbeds, files };
}

/** "Tags: #a #b · status: draft" from the frontmatter (aliases are used for links, not shown). */
function propsLine(props: [string, string[]][]): string {
  const parts: string[] = [];
  for (const [key, values] of props) {
    if (!values.length || /^alias(es)?$/i.test(key)) continue;
    if (/^tags?$/i.test(key)) {
      parts.push(`Tags: ${values.map((t) => `#${t.replace(/^#/, "")}`).join(" ")}`);
    } else {
      parts.push(`${key}: ${values.join(", ")}`);
    }
  }
  return parts.length ? `*${escapeText(parts.join(" · "))}*` : "";
}

/** Markdown-escape text that came out of link syntax, so it stays literal. */
const escapeText = (s: string) => s.replace(/([\\`*_[\]<>])/g, "\\$1");
const escapeLabel = (s: string) => s.replace(/([\\[\]])/g, "\\$1");
