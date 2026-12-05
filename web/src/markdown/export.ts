// Markdown export: a whole space as a zip of Markdown files, one per page.
//
// - Pages become `Title.md`; a page's subpages go in a folder of the same name
//   next to it (`Title/Child.md`), the layout the Obsidian import reads back.
// - Links to pages and page blocks become relative links to their `.md` files.
// - Images and files are saved in `attachments/`, drawings as SVG files there.
//
// The pure parts (file names, paths, block rewriting) are unit tested in
// export.test.ts; `exportSpace` fetches the pages and files through the space's API.

import { BlockNoteEditor } from "@blocknote/core";
import { zipSync } from "fflate";

import { errorMessage, FILE_URL_SCHEME, type Doc, type SpaceApi } from "../api";
import { drawingSvg, parseStrokes } from "../drawing";
import { schema } from "../editorSchema";
import { PAGE_LINK_SCHEME } from "../obsidian/convert";

export const ATTACHMENTS_DIR = "attachments";
const MAX_NAME = 100;

/** A title or file name made safe for every file system ("Untitled" if nothing is left). */
export function safeName(name: string): string {
  const cleaned = name
    .replace(/[\\/:*?"<>|\u0000-\u001f]/g, "-")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/^\.+/, "")
    .replace(/[. ]+$/, "")
    .slice(0, MAX_NAME)
    .trim();
  return cleaned || "Untitled";
}

/** `name`, or `name (2)`, `name (3)`, … if `taken` (lowercased) has it; the result is added to `taken`. */
export function uniqueName(name: string, taken: Set<string>, extension = ""): string {
  let candidate = name + extension;
  for (let n = 2; taken.has(candidate.toLowerCase()); n++) candidate = `${name} (${n})${extension}`;
  taken.add(candidate.toLowerCase());
  return candidate;
}

/** Each page's path in the export (`A.md`, `A/B.md`), siblings in sidebar order. */
export function pagePaths(docs: Doc[]): Map<string, string> {
  const byParent = new Map<string | null, Doc[]>();
  const ids = new Set(docs.map((d) => d.id));
  for (const d of docs) {
    // A page whose parent isn't exported goes to the top level.
    const parent = d.parentId && ids.has(d.parentId) ? d.parentId : null;
    byParent.set(parent, [...(byParent.get(parent) ?? []), d]);
  }
  const paths = new Map<string, string>();
  // The attachments folder is reserved at the top level.
  const walk = (parent: string | null, folder: string, taken: Set<string>) => {
    const children = (byParent.get(parent) ?? []).sort(
      (a, b) => a.sortOrder - b.sortOrder || Date.parse(a.createdAt) - Date.parse(b.createdAt),
    );
    for (const d of children) {
      const base = uniqueName(safeName(d.title), taken);
      taken.add(`${base}.md`.toLowerCase());
      paths.set(d.id, `${folder}${base}.md`);
      walk(d.id, `${folder}${base}/`, new Set());
    }
  };
  walk(null, "", new Set([ATTACHMENTS_DIR]));
  return paths;
}

/** A link from the file at `from` to the file at `to` (both relative to the export root), URL-encoded. */
export function relativeLink(from: string, to: string): string {
  const fromDirs = from.split("/").slice(0, -1);
  const target = to.split("/");
  let common = 0;
  while (common < fromDirs.length && common < target.length - 1 && fromDirs[common] === target[common]) common++;
  const parts = [...fromDirs.slice(common).map(() => ".."), ...target.slice(common)];
  return parts.map(encodeURIComponent).join("/");
}

/** What `rewriteBlocks` needs to know about the export. */
export interface LinkTargets {
  /** The file being written. */
  from: string;
  /** Page ID to its path. */
  pages: Map<string, string>;
  /** Attachment URL (`notetaker-file:<id>`) to its path in the export. */
  files: Map<string, string>;
  /** Drawing block ID to its SVG's path in the export. */
  drawings: Map<string, string>;
  /** Page ID to its title (for page blocks). */
  titles: Map<string, string>;
}

type Json = { [key: string]: unknown };

/** The page's blocks with our own blocks and links turned into plain Markdown-friendly ones. */
export function rewriteBlocks(blocks: Json[], t: LinkTargets): Json[] {
  const link = (url: string): string | null => {
    if (url.startsWith(PAGE_LINK_SCHEME)) {
      const path = t.pages.get(url.slice(PAGE_LINK_SCHEME.length));
      return path ? relativeLink(t.from, path) : null;
    }
    if (url.startsWith(FILE_URL_SCHEME)) {
      const path = t.files.get(url);
      return path ? relativeLink(t.from, path) : null;
    }
    return url;
  };
  const text = (value: string) => ({ type: "text", text: value, styles: {} });

  // Inline content: links to pages and files point at their exported files;
  // links whose target isn't exported become plain text.
  const inline = (value: unknown): unknown => {
    if (Array.isArray(value)) {
      return value.flatMap((item) => {
        const node = item as Json;
        if (node?.type === "link" && typeof node.href === "string") {
          const href = link(node.href);
          return href ? [{ ...node, href }] : (node.content as unknown[]);
        }
        return [inline(item)];
      });
    }
    if (value && typeof value === "object") {
      return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, inline(v)]));
    }
    return value;
  };

  return blocks.map((block) => {
    const props = (block.props ?? {}) as Json;
    const children = rewriteBlocks((block.children ?? []) as Json[], t);
    const base = { id: block.id, children };
    if (block.type === "pageLink") {
      const pageId = String(props.pageId ?? "");
      const path = t.pages.get(pageId);
      const title = t.titles.get(pageId) || "Untitled";
      return {
        ...base,
        type: "paragraph",
        content: path
          ? [{ type: "link", href: relativeLink(t.from, path), content: [text(title)] }]
          : [text(`${title} (not exported)`)],
      };
    }
    if (block.type === "drawing") {
      const path = t.drawings.get(String(block.id));
      return path
        ? { ...base, type: "image", props: { url: relativeLink(t.from, path), name: "Drawing", caption: "" } }
        : { ...base, type: "paragraph", content: [text("(drawing)")] };
    }
    if (typeof props.url === "string" && props.url.startsWith(FILE_URL_SCHEME)) {
      const url = link(props.url);
      if (!url) return { ...base, type: "paragraph", content: [text(`(missing file: ${props.name || "file"})`)] };
      return { ...block, ...base, props: { ...props, url } };
    }
    return { ...block, ...base, content: inline(block.content) };
  });
}

/** Attachment and drawing blocks anywhere in a page (nested children too). */
function collect(blocks: Json[], files: Set<string>, drawings: Json[]) {
  for (const block of blocks) {
    const url = (block.props as Json | undefined)?.url;
    if (typeof url === "string" && url.startsWith(FILE_URL_SCHEME)) files.add(url);
    if (block.type === "drawing") drawings.push(block);
    // Links to files inside the text.
    for (const match of JSON.stringify(block.content ?? null).matchAll(/notetaker-file:[0-9a-f-]+/g)) files.add(match[0]);
    collect((block.children ?? []) as Json[], files, drawings);
  }
}

export interface ExportResult {
  zip: Uint8Array;
  pages: number;
  files: number;
  /** Files that couldn't be fetched (they're left out). */
  failed: { name: string; message: string }[];
}

/** Export a workspace's pages (not the trash) as a zip of Markdown files. */
export async function exportSpace(
  api: SpaceApi,
  docs: Doc[],
  onProgress: (done: number, total: number) => void,
): Promise<ExportResult> {
  const editor = BlockNoteEditor.create({ schema });
  const pages = pagePaths(docs);
  const titles = new Map(docs.map((d) => [d.id, d.title]));
  const output: Record<string, Uint8Array> = {};
  const encoder = new TextEncoder();
  const fileNames = new Map<string, string>();
  const takenFiles = new Set<string>();
  const failed: ExportResult["failed"] = [];
  let drawingCount = 0;

  /** Fetch an attachment once, and give it a unique name in attachments/. */
  const addFile = async (url: string, name: string) => {
    if (fileNames.has(url)) return;
    try {
      const res = await fetch(api.fileSrc(url));
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const data = new Uint8Array(await res.arrayBuffer());
      const dot = name.lastIndexOf(".");
      const stem = safeName(dot > 0 ? name.slice(0, dot) : name);
      const extension = dot > 0 ? `.${safeName(name.slice(dot + 1))}` : "";
      const path = `${ATTACHMENTS_DIR}/${uniqueName(stem, takenFiles, extension)}`;
      output[path] = data;
      fileNames.set(url, path);
    } catch (e) {
      failed.push({ name, message: errorMessage(e) });
    }
  };

  let done = 0;
  for (const doc of docs) {
    const from = pages.get(doc.id)!;
    const blocks = (await api.getDocumentBlocks(doc.id)).map((b) => b.content as Json);

    const files = new Set<string>();
    const drawingBlocks: Json[] = [];
    collect(blocks, files, drawingBlocks);
    const names = new Map<string, string>();
    const nameOf = (list: Json[]) =>
      list.forEach((b) => {
        const props = (b.props ?? {}) as Json;
        if (typeof props.url === "string" && typeof props.name === "string" && props.name) names.set(props.url, props.name);
        nameOf((b.children ?? []) as Json[]);
      });
    nameOf(blocks);
    for (const url of files) await addFile(url, names.get(url) || "file");

    const drawings = new Map<string, string>();
    for (const block of drawingBlocks) {
      const props = (block.props ?? {}) as Json;
      const path = `${ATTACHMENTS_DIR}/${uniqueName(`Drawing ${++drawingCount}`, takenFiles, ".svg")}`;
      output[path] = encoder.encode(drawingSvg(parseStrokes(String(props.strokes ?? "")), Number(props.height) || 400));
      drawings.set(String(block.id), path);
    }

    const rewritten = rewriteBlocks(blocks, { from, pages, files: fileNames, drawings, titles });
    const markdown = editor.blocksToMarkdownLossy(rewritten as never);
    output[from] = encoder.encode(markdown);
    onProgress(++done, docs.length);
  }

  return {
    zip: zipSync(output),
    pages: docs.length,
    files: fileNames.size + drawingCount,
    failed,
  };
}
