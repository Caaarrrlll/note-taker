import { describe, expect, it } from "vitest";

import {
  aliasesOf,
  buildTree,
  convertNote,
  FILE_BLOCK_MARKER,
  makeFileResolver,
  findVaultRoot,
  makeResolver,
  PAGE_BLOCK_MARKER,
  PAGE_LINK_SCHEME,
  splitFrontmatter,
  type VaultNode,
} from "./convert";

/** "Title(note path)" per node, children in brackets, for compact assertions. */
const show = (nodes: VaultNode[]): string =>
  nodes
    .map((n) => `${n.title}${n.notePath ? `(${n.notePath})` : ""}${n.children.length ? `[${show(n.children)}]` : ""}`)
    .join(", ");

describe("buildTree", () => {
  it("nests notes in folders, folders first, then by name", () => {
    const { roots, skipped } = buildTree([
      "Zebra.md",
      "apple.md",
      "Projects/Garden.md",
      "Projects/Kitchen 10.md",
      "Projects/Kitchen 9.md",
      "Projects/Old/Shed.md",
      "img/photo.png",
    ]);
    expect(show(roots)).toBe(
      "Projects[Old[Shed(Projects/Old/Shed.md)], Garden(Projects/Garden.md), Kitchen 9(Projects/Kitchen 9.md), Kitchen 10(Projects/Kitchen 10.md)], apple(apple.md), Zebra(Zebra.md)",
    );
    expect(skipped).toEqual(["img/photo.png"]);
  });

  it("uses folder notes as the folder's page (beside or inside the folder)", () => {
    const { roots } = buildTree(["Home.md", "Home/Kitchen.md", "Work/Work.md", "Work/Plan.md"]);
    expect(show(roots)).toBe("Home(Home.md)[Kitchen(Home/Kitchen.md)], Work(Work/Work.md)[Plan(Work/Plan.md)]");
  });

  it("leaves out hidden folders and folders without notes", () => {
    const { roots, skipped } = buildTree([".obsidian/app.json", ".trash/Old.md", "attachments/a.pdf", "Note.md"]);
    expect(show(roots)).toBe("Note(Note.md)");
    expect(skipped).toEqual(["attachments/a.pdf"]);
  });
});

describe("findVaultRoot", () => {
  it("finds the shallowest folder holding .obsidian", () => {
    expect(findVaultRoot(["Notes/Library/.obsidian/app.json", "Notes/Library/A.md", "Notes/x.txt"])).toBe("Notes/Library");
    expect(findVaultRoot(["Vault/.obsidian/app.json", "Vault/Old/.obsidian/app.json"])).toBe("Vault");
    expect(findVaultRoot([".obsidian/app.json", "A.md"])).toBe("");
    expect(findVaultRoot(["Vault/A.md", "Vault/.obsidian"])).toBeNull();
  });
});

describe("frontmatter", () => {
  it("reads key: value pairs, lists and inline lists", () => {
    const text = "---\ntags:\n  - garden\n  - home\naliases: [Veggies, 'Beds']\nstatus: draft\n---\n# Body\n";
    const { body, props } = splitFrontmatter(text);
    expect(body).toBe("# Body\n");
    expect(props).toEqual([
      ["tags", ["garden", "home"]],
      ["aliases", ["Veggies", "Beds"]],
      ["status", ["draft"]],
    ]);
    expect(aliasesOf(text)).toEqual(["Veggies", "Beds"]);
  });

  it("leaves text without frontmatter alone", () => {
    expect(splitFrontmatter("Hello\n---\nworld").body).toBe("Hello\n---\nworld");
  });
});

describe("convertNote", () => {
  const resolve = makeResolver([
    { path: "Projects/Garden.md", id: "g1", aliases: ["Veggies"] },
    { path: "Recipes.md", id: "r1", aliases: [] },
    { path: "Other/Recipes.md", id: "r2", aliases: [] },
  ]);

  it("turns wikilinks into page links and page blocks", () => {
    const { markdown, unresolved } = convertNote(
      "See [[Garden]], [[Recipes|my recipes]] and [[Projects/Garden#Beds]].\n[[Veggies]]\n[[Nowhere]] too",
      resolve,
    );
    expect(markdown).toBe(
      [
        `See [Garden](${PAGE_LINK_SCHEME}g1), [my recipes](${PAGE_LINK_SCHEME}r1) and [Projects/Garden#Beds](${PAGE_LINK_SCHEME}g1).`,
        "",
        `${PAGE_BLOCK_MARKER}g1`,
        "",
        "Nowhere too",
      ].join("\n"),
    );
    expect(unresolved).toEqual(["Nowhere"]);
  });

  it("prefers the full path, then the first note with that name", () => {
    expect(resolve("Other/Recipes")).toBe("r2");
    expect(resolve("recipes.md")).toBe("r1");
    expect(resolve("missing")).toBeNull();
  });

  it("converts callouts, embeds, comments and highlights", () => {
    const { markdown, skippedEmbeds } = convertNote(
      "> [!warning] Frost\n> Cover the beds.\n> [!tip]\n![[photo.png|300]] ![alt](img/a.jpg) ![web](https://x.test/a.png)\nKeep %%hidden%%this ==bright==.",
      resolve,
    );
    expect(markdown).toBe(
      [
        "> **Warning: Frost**",
        "> Cover the beds.",
        "> **Tip**",
        "*(not imported: photo.png)* *(not imported: img/a.jpg)* ![web](https://x.test/a.png)",
        "Keep this bright.",
      ].join("\n"),
    );
    expect(skippedEmbeds).toEqual(["photo.png", "img/a.jpg"]);
  });

  it("puts tags and properties at the top and leaves code blocks alone", () => {
    const { markdown } = convertNote(
      "---\ntags: [garden]\nstatus: draft\naliases: [x]\n---\n```\n[[Garden]] ==code==\n```\nAfter [[Garden]]",
      resolve,
    );
    expect(markdown).toBe(
      ["*Tags: #garden · status: draft*", "", "```", "[[Garden]] ==code==", "```", `After [Garden](${PAGE_LINK_SCHEME}g1)`].join(
        "\n",
      ),
    );
  });
});

describe("embedded files", () => {
  const files = makeFileResolver(["attachments/photo.png", "Projects/img/plan 1.png", "photo.png", "docs/Guide.pdf"]);
  const resolve = makeResolver([{ path: "Projects/Garden.md", id: "g1", aliases: [] }]);

  it("finds files by path, relative to the note, then by name (shortest path first)", () => {
    expect(files("attachments/photo.png", "A.md")).toBe("attachments/photo.png");
    expect(files("img/plan 1.png", "Projects/Garden.md")).toBe("Projects/img/plan 1.png");
    expect(files("../photo.png", "Projects/Garden.md")).toBe("photo.png");
    expect(files("PHOTO.PNG", "Deep/Down/Note.md")).toBe("photo.png");
    expect(files("/guide.pdf", "x.md")).toBe("docs/Guide.pdf");
    expect(files("missing.png", "x.md")).toBeNull();
  });

  it("turns embeds into file and page markers on their own lines", () => {
    const { markdown, files: used, skippedEmbeds } = convertNote(
      "Look: ![[photo.png|200]] and ![plan](img/plan%201.png)\n![[Guide.pdf]]\n![[Garden]]\n![[gone.png]]",
      resolve,
      files,
      "Projects/Garden.md",
    );
    expect(used).toEqual(["photo.png", "Projects/img/plan 1.png", "docs/Guide.pdf"]);
    expect(skippedEmbeds).toEqual(["gone.png"]);
    const lines = markdown.split("\n").filter(Boolean);
    expect(lines).toEqual([
      "Look: ",
      `${FILE_BLOCK_MARKER}0`,
      " and ",
      `${FILE_BLOCK_MARKER}1`,
      `${FILE_BLOCK_MARKER}2`,
      `${PAGE_BLOCK_MARKER}g1`,
      "*(not imported: gone.png)*",
    ]);
  });
});

describe("Markdown links to notes", () => {
  const resolve = makeResolver([
    { path: "Home.md", id: "h", aliases: [] },
    { path: "Home/My child.md", id: "c", aliases: [] },
    { path: "Other.md", id: "o", aliases: [] },
  ]);

  it("become page links, relative to the note", () => {
    const { markdown } = convertNote(
      "See [child](Home/My%20child.md) and [back](../Other.md), [web](https://example.org/a.md), [gone](Nope.md)",
      resolve,
      undefined,
      "Home/My child.md",
    );
    expect(markdown).toBe(
      `See [child](${PAGE_LINK_SCHEME}c) and [back](${PAGE_LINK_SCHEME}o), [web](https://example.org/a.md), [gone](Nope.md)`,
    );
  });

  it("alone on a line become page blocks", () => {
    const { markdown } = convertNote("Intro\n[My child](<Home/My child.md>)\n[web](https://example.org/x.md)", resolve, undefined, "Home.md");
    expect(markdown.split("\n").filter(Boolean)).toEqual(["Intro", `${PAGE_BLOCK_MARKER}c`, "[web](https://example.org/x.md)"]);
  });
});
