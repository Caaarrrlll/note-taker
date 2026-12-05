import { describe, expect, it } from "vitest";

import type { Doc } from "../api";
import { pagePaths, relativeLink, rewriteBlocks, safeName, uniqueName } from "./export";

let order = 0;
const doc = (id: string, title: string, parentId: string | null = null): Doc => ({
  id,
  title,
  workspaceId: "w",
  parentId,
  isArchived: false,
  sortOrder: order++,
  createdAt: "2026-01-01T00:00:00Z",
  updatedAt: "2026-01-01T00:00:00Z",
});
const text = (t: string) => ({ type: "text", text: t, styles: {} });

describe("markdown export", () => {
  it("makes titles safe file names", () => {
    expect(safeName("Plans: 2026/27?")).toBe("Plans- 2026-27-");
    expect(safeName("  ...hidden.  ")).toBe("hidden");
    expect(safeName("")).toBe("Untitled");
    expect(safeName("x".repeat(300))).toHaveLength(100);
  });

  it("numbers duplicate names, ignoring case", () => {
    const taken = new Set<string>();
    expect(uniqueName("Notes", taken)).toBe("Notes");
    expect(uniqueName("notes", taken)).toBe("notes (2)");
    expect(uniqueName("Notes", taken)).toBe("Notes (3)");
    expect(uniqueName("a", taken, ".png")).toBe("a.png");
    expect(uniqueName("A", taken, ".png")).toBe("A (2).png");
  });

  it("lays pages out as files and folders", () => {
    const paths = pagePaths([
      doc("1", "Home"),
      doc("2", "Child", "1"),
      doc("3", "Child", "1"),
      doc("4", ""),
      doc("5", "attachments"),
      doc("6", "Orphan", "gone"),
    ]);
    expect(Object.fromEntries(paths)).toEqual({
      "1": "Home.md",
      "2": "Home/Child.md",
      "3": "Home/Child (2).md",
      "4": "Untitled.md",
      "5": "attachments (2).md",
      "6": "Orphan.md",
    });
  });

  it("links relative to the file, URL-encoded", () => {
    expect(relativeLink("Home.md", "Home/My child.md")).toBe("Home/My%20child.md");
    expect(relativeLink("Home/Child.md", "Other.md")).toBe("../Other.md");
    expect(relativeLink("A/B/C.md", "A/D.md")).toBe("../D.md");
    expect(relativeLink("A/B.md", "attachments/x (2).png")).toBe("../attachments/x%20(2).png");
  });

  it("turns our blocks and links into plain Markdown ones", () => {
    const blocks = rewriteBlocks(
      [
        { id: "a", type: "pageLink", props: { pageId: "2" }, children: [] },
        { id: "b", type: "pageLink", props: { pageId: "gone" }, children: [] },
        { id: "c", type: "drawing", props: { strokes: "[]", height: 400 }, children: [] },
        { id: "d", type: "image", props: { url: "notetaker-file:f1", name: "cat.png" }, children: [] },
        { id: "e", type: "file", props: { url: "notetaker-file:missing", name: "x.pdf" }, children: [] },
        {
          id: "f",
          type: "paragraph",
          content: [
            text("See "),
            { type: "link", href: "notetaker-page:2", content: [text("child")] },
            text(" and "),
            { type: "link", href: "notetaker-page:gone", content: [text("old")] },
            { type: "link", href: "https://example.org", content: [text("web")] },
          ],
          children: [{ id: "g", type: "pageLink", props: { pageId: "2" }, children: [] }],
        },
      ],
      {
        from: "Home.md",
        pages: new Map([["2", "Home/Child page.md"]]),
        files: new Map([["notetaker-file:f1", "attachments/cat.png"]]),
        drawings: new Map([["c", "attachments/Drawing 1.svg"]]),
        titles: new Map([["2", "Child page"], ["gone", "Old"]]),
      },
    );
    expect(blocks[0]).toMatchObject({
      type: "paragraph",
      content: [{ type: "link", href: "Home/Child%20page.md", content: [text("Child page")] }],
    });
    expect(blocks[1]).toMatchObject({ type: "paragraph", content: [text("Old (not exported)")] });
    expect(blocks[2]).toMatchObject({ type: "image", props: { url: "attachments/Drawing%201.svg" } });
    expect(blocks[3]).toMatchObject({ type: "image", props: { url: "attachments/cat.png", name: "cat.png" } });
    expect(blocks[4]).toMatchObject({ type: "paragraph", content: [text("(missing file: x.pdf)")] });
    expect(blocks[5].content).toEqual([
      text("See "),
      { type: "link", href: "Home/Child%20page.md", content: [text("child")] },
      text(" and "),
      text("old"),
      { type: "link", href: "https://example.org", content: [text("web")] },
    ]);
    expect((blocks[5].children as { type: string }[])[0].type).toBe("paragraph");
  });
});
