import { describe, expect, it } from "vitest";

import { flushPendingSaves, hasUnsavedEdits, registerFlusher, trackSave } from "./pendingSaves";

describe("pending saves", () => {
  it("flushes waiting edits and waits for saves on their way", async () => {
    let waiting = true;
    let saved = false;
    const unregister = registerFlusher(
      () => {
        waiting = false;
        void trackSave(new Promise((resolve) => setTimeout(resolve, 10)).then(() => (saved = true)));
      },
      () => waiting,
    );
    expect(hasUnsavedEdits()).toBe(true);

    await flushPendingSaves();
    expect(saved).toBe(true);
    expect(hasUnsavedEdits()).toBe(false);
    unregister();
  });

  it("stops waiting for a save that hangs, and forgets failed saves", async () => {
    let finish!: () => void;
    void trackSave(new Promise<void>((resolve) => (finish = resolve)));
    const start = Date.now();
    await flushPendingSaves(20);
    expect(Date.now() - start).toBeLessThan(1000);
    expect(hasUnsavedEdits()).toBe(true);

    finish();
    await expect(trackSave(Promise.reject(new Error("offline")))).rejects.toThrow("offline");
    await flushPendingSaves();
    expect(hasUnsavedEdits()).toBe(false);
  });
});
