import { describe, expect, it } from "vitest";

import { shortcutFor, shortcutList, type KeyPress } from "./shortcuts";

const press = (key: string, mods: Partial<KeyPress> = {}): KeyPress => ({
  key,
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  ...mods,
});

describe("shortcuts on Windows and Linux", () => {
  const on = (e: KeyPress) => shortcutFor(e, false);

  it("maps the app shortcuts", () => {
    expect(on(press("k", { ctrlKey: true }))).toBe("search");
    expect(on(press("K", { ctrlKey: true }))).toBe("search");
    expect(on(press("\\", { ctrlKey: true }))).toBe("toggleSidebar");
    expect(on(press("n", { ctrlKey: true, altKey: true }))).toBe("newPage");
    expect(on(press("ArrowLeft", { altKey: true }))).toBe("back");
    expect(on(press("ArrowRight", { altKey: true }))).toBe("forward");
    expect(on(press("[", { ctrlKey: true }))).toBe("back");
    expect(on(press("]", { ctrlKey: true }))).toBe("forward");
    expect(on(press("ArrowUp", { altKey: true }))).toBe("parent");
    expect(on(press("F2"))).toBe("rename");
    expect(on(press("s", { ctrlKey: true }))).toBe("save");
    expect(on(press("/", { ctrlKey: true }))).toBe("help");
    // Layouts where "/" is Shift+7.
    expect(on(press("/", { ctrlKey: true, shiftKey: true }))).toBe("help");
  });

  it("ignores plain typing, editor keys and AltGr characters", () => {
    expect(on(press("n"))).toBeNull();
    expect(on(press("ArrowLeft"))).toBeNull();
    expect(on(press("ArrowLeft", { ctrlKey: true }))).toBeNull();
    expect(on(press("b", { ctrlKey: true }))).toBeNull();
    expect(on(press("z", { ctrlKey: true, shiftKey: true }))).toBeNull();
    expect(on(press("s", { ctrlKey: true, shiftKey: true }))).toBeNull();
    expect(on(press("F2", { shiftKey: true }))).toBeNull();
    // AltGr+N on a Polish keyboard types "ń" (Windows reports Ctrl+Alt).
    expect(on(press("ń", { ctrlKey: true, altKey: true, code: "KeyN" }))).toBeNull();
    // AltGr+8 on a German keyboard types "[".
    expect(on(press("[", { ctrlKey: true, altKey: true }))).toBeNull();
  });
});

describe("shortcuts on Apple keyboards", () => {
  const on = (e: KeyPress) => shortcutFor(e, true);

  it("uses Cmd, and the physical N key with Option", () => {
    expect(on(press("k", { metaKey: true }))).toBe("search");
    expect(on(press("˜", { metaKey: true, altKey: true, code: "KeyN" }))).toBe("newPage");
    expect(on(press("[", { metaKey: true }))).toBe("back");
    expect(on(press("ArrowUp", { metaKey: true, altKey: true }))).toBe("parent");
  });

  it("leaves Option+arrows to the text cursor", () => {
    expect(on(press("ArrowLeft", { altKey: true }))).toBeNull();
    expect(on(press("ArrowUp", { altKey: true }))).toBeNull();
  });
});

describe("shortcut list", () => {
  it("names the platform's keys and lists space switching on desktop only", () => {
    const keys = (apple: boolean, desktop: boolean) =>
      shortcutList(apple, desktop).flatMap((g) => g.rows.map((r) => r.keys));
    expect(keys(false, false)).toContain("Ctrl+K");
    expect(keys(true, false)).toContain("Cmd+K");
    expect(keys(false, true)).toContain("Ctrl+1 … Ctrl+9");
    expect(keys(false, false)).not.toContain("Ctrl+1 … Ctrl+9");
  });
});
