// Obsidian vault import: creates the pages through the space's normal API, so
// it works the same for every storage (local file, database server, Note Taker
// server) and in both the desktop and the web app.
import { BlockNoteEditor } from "@blocknote/core";

import { errorMessage, type BlockInput, type SpaceApi } from "../api";
import { isValidLink, schema } from "../editorSchema";
import {
  aliasesOf,
  buildTree,
  convertNote,
  FILE_BLOCK_MARKER,
  makeFileResolver,
  makeResolver,
  PAGE_BLOCK_MARKER,
  type VaultNode,
} from "./convert";

/** A file from the chosen vault folder; `path` is relative to the vault, with `/`. */
export interface VaultFile {
  path: string;
  file: Blob;
}

export interface ImportReport {
  pages: number;
  /** The page holding the import, or the first imported page at the top level. */
  firstPageId: string | null;
  /** Wikilinks to notes that aren't in the vault, per note. */
  unresolved: { note: string; targets: string[] }[];
  /** Embeds and local images whose file isn't in the vault, per note. */
  embeds: { note: string; targets: string[] }[];
  /** Images and files uploaded (each once, however many notes use it). */
  files: number;
  /** Files that couldn't be uploaded (too big, for example). */
  failedFiles: { path: string; message: string }[];
  /** Non-Markdown files no note uses. */
  skippedFiles: string[];
}

/** What a vault folder contains, before importing. */
export function summarize(files: VaultFile[]) {
  const { roots, skipped } = buildTree(files.map((f) => f.path));
  let notes = 0;
  let folders = 0;
  const walk = (nodes: VaultNode[]) =>
    nodes.forEach((n) => {
      if (n.notePath) notes++;
      if (n.children.length) folders++;
      walk(n.children);
    });
  walk(roots);
  return { notes, folders, skipped: skipped.length };
}

/**
 * Import a vault into a workspace. With `containerTitle`, everything goes into a
 * new top-level page of that name; otherwise the vault's top level becomes the
 * space's top level. `onProgress(done, total)` counts pages.
 */
export async function importVault(
  api: SpaceApi,
  workspaceId: string,
  files: VaultFile[],
  containerTitle: string | null,
  onProgress: (done: number, total: number) => void,
): Promise<ImportReport> {
  const { roots, skipped } = buildTree(files.map((f) => f.path));
  const byPath = new Map(files.map((f) => [f.path, f]));
  const texts = new Map<string, string>();

  // Read every note first: aliases are needed to resolve links in any note.
  const nodes: VaultNode[] = [];
  const collect = (list: VaultNode[]) =>
    list.forEach((n) => {
      nodes.push(n);
      collect(n.children);
    });
  collect(roots);
  for (const node of nodes) {
    if (node.notePath) texts.set(node.notePath, await byPath.get(node.notePath)!.file.text());
  }

  const total = nodes.length + (containerTitle ? 1 : 0);
  let done = 0;
  const report: ImportReport = {
    pages: 0,
    firstPageId: null,
    unresolved: [],
    embeds: [],
    files: 0,
    failedFiles: [],
    skippedFiles: [],
  };

  // 1. Create every page (parents first), so links can point anywhere.
  const ids = new Map<VaultNode, string>();
  const create = async (title: string, parentId: string | null) => {
    const doc = await api.createDocument(workspaceId, title, parentId);
    report.pages++;
    report.firstPageId ??= doc.id;
    onProgress(++done, total);
    return doc.id;
  };
  const containerId = containerTitle ? await create(containerTitle, null) : null;
  const createAll = async (list: VaultNode[], parentId: string | null) => {
    for (const node of list) {
      const id = await create(node.title, parentId);
      ids.set(node, id);
      await createAll(node.children, id);
    }
  };
  await createAll(roots, containerId);

  // 2. Fill them: the converted note, then a "page" block per child page.
  const resolve = makeResolver(
    nodes
      .filter((n) => n.notePath)
      .map((n) => ({ path: n.notePath!, id: ids.get(n)!, aliases: aliasesOf(texts.get(n.notePath!)!) })),
  );
  const resolveFile = makeFileResolver(skipped);
  const editor = BlockNoteEditor.create({ schema, links: { isValidLink } });
  const pageBlock = (pageId: string): BlockInput => {
    const id = crypto.randomUUID();
    return { id, blockType: "pageLink", content: { id, type: "pageLink", props: { pageId }, children: [] } };
  };

  // Each file is uploaded once, the first time a note uses it.
  const uploads = new Map<string, Promise<BlockInput | null>>();
  const fileBlock = (path: string): Promise<BlockInput | null> => {
    let upload = uploads.get(path);
    if (!upload) {
      const file = byPath.get(path)!.file;
      const name = path.slice(path.lastIndexOf("/") + 1);
      upload = api.uploadFile(workspaceId, file, name).then(
        (uploaded) => {
          report.files++;
          const kind = uploaded.mimeType.split("/")[0];
          const type = kind === "image" || kind === "video" || kind === "audio" ? kind : "file";
          const id = crypto.randomUUID();
          return { id, blockType: type, content: { id, type, props: { url: uploaded.url, name }, children: [] } };
        },
        (e) => {
          report.failedFiles.push({ path, message: errorMessage(e) });
          return null;
        },
      );
      uploads.set(path, upload);
    }
    return upload;
  };

  for (const node of nodes) {
    const blocks: BlockInput[] = [];
    if (node.notePath) {
      const converted = convertNote(texts.get(node.notePath)!, resolve, resolveFile, node.notePath);
      if (converted.unresolved.length) report.unresolved.push({ note: node.notePath, targets: converted.unresolved });
      if (converted.skippedEmbeds.length) report.embeds.push({ note: node.notePath, targets: converted.skippedEmbeds });
      for (const block of editor.tryParseMarkdownToBlocks(converted.markdown)) {
        const pageId = marker(block, PAGE_BLOCK_MARKER);
        const fileIndex = marker(block, FILE_BLOCK_MARKER);
        if (pageId) {
          blocks.push(pageBlock(pageId));
        } else if (fileIndex) {
          const file = await fileBlock(converted.files[Number(fileIndex)]);
          if (file) blocks.push(file);
        } else {
          blocks.push({ id: block.id, blockType: block.type, content: block });
        }
      }
    }
    // Subpages the note doesn't already show as a page block go at the end.
    const shown = new Set(blocks.map((b) => (b.content as { props?: { pageId?: string } }).props?.pageId));
    node.children.forEach((child) => {
      if (!shown.has(ids.get(child))) blocks.push(pageBlock(ids.get(child)!));
    });
    if (blocks.length) await api.saveDocumentBlocks(ids.get(node)!, blocks);
  }
  if (containerId) await api.saveDocumentBlocks(containerId, roots.map((n) => pageBlock(ids.get(n)!)));
  report.skippedFiles = skipped.filter((path) => !uploads.has(path));
  return report;
}

/** What follows `prefix` in a paragraph that holds only a marker (page ID or file index). */
function marker(block: { type: string; content?: unknown }, prefix: string): string | null {
  if (block.type !== "paragraph" || !Array.isArray(block.content) || block.content.length !== 1) return null;
  const only = block.content[0] as { type?: string; text?: string };
  const text = only.type === "text" ? (only.text ?? "").trim() : "";
  return text.startsWith(prefix) ? text.slice(prefix.length) : null;
}
