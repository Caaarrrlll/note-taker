import { beforeEach, describe, expect, it, vi } from "vitest";

import { errorMessage, saveFile, spaceApi } from "./api";

// Tests run in the desktop mode, so every call goes through Tauri's `invoke`
// (`vi.mock` is hoisted above the imports).
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke,
  convertFileSrc: (path: string, protocol: string) => `${protocol}://localhost/${encodeURIComponent(path)}`,
}));

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue(undefined);
});

describe("spaceApi", () => {
  it("sends the space ID with every note command", async () => {
    const api = spaceApi("space-1");
    await api.listDocuments("ws-1");
    await api.createDocument("ws-1", "Title", null);
    await api.moveDocument("doc-1", "parent-1");
    expect(invoke.mock.calls).toEqual([
      ["list_documents", { spaceId: "space-1", workspaceId: "ws-1" }],
      ["create_document", { spaceId: "space-1", workspaceId: "ws-1", title: "Title", parentId: null }],
      // An omitted position is sent as null (the Rust side takes an Option).
      ["move_document", { spaceId: "space-1", id: "doc-1", parentId: "parent-1", position: null }],
    ]);
  });

  it("uploads raw bytes with percent-encoded details in the headers", async () => {
    const api = spaceApi("space 1");
    const file = new Blob([new Uint8Array([1, 2, 3])], { type: "image/png" });
    await api.uploadFile("ws-1", file, "Ünïcode name.png");

    const [command, body, options] = invoke.mock.calls[0];
    expect(command).toBe("upload_attachment");
    expect(body).toEqual(new Uint8Array([1, 2, 3]));
    expect(options.headers).toEqual({
      "space-id": "space%201",
      "workspace-id": "ws-1",
      "file-name": "%C3%9Cn%C3%AFcode%20name.png",
      "mime-type": "image%2Fpng",
    });
  });

  it("serves stored files through the app's file protocol", () => {
    const api = spaceApi("space-1");
    expect(api.fileSrc("notetaker-file:abc")).toBe(`notetaker-file://localhost/${encodeURIComponent("space-1/abc")}`);
    expect(api.fileSrc("https://example.org/a.png")).toBe("https://example.org/a.png");
  });
});

describe("saveFile and errors", () => {
  it("passes the export's file name in a header", async () => {
    invoke.mockResolvedValue(true);
    const data = new Uint8Array([9]);
    expect(await saveFile(data, "My space.zip")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("save_export", data, { headers: { "file-name": "My%20space.zip" } });
  });

  it("shows a command error's message", () => {
    expect(errorMessage({ kind: "notFound", message: "Page not found" })).toBe("Page not found");
    expect(errorMessage("plain")).toBe("plain");
  });
});
