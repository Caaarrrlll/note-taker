// Desktop auto-update (Tauri updater plugin). Updates come from the latest
// *published* GitHub release and must be signed with the release key.
import { useCallback, useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";

import { errorMessage, IS_WEB } from "./api";
import { flushPendingSaves } from "./pendingSaves";

export type UpdateState =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "upToDate"; version: string }
  | { kind: "available"; update: Update }
  | { kind: "installing"; percent: number | null }
  | { kind: "error"; during: "check" | "install"; message: string };

export function useUpdater() {
  const [state, setState] = useState<UpdateState>({ kind: "idle" });

  /** `manual`: the user asked, so also report "up to date" and errors. */
  const checkNow = useCallback(async (manual: boolean) => {
    if (IS_WEB) return;
    if (manual) setState({ kind: "checking" });
    try {
      if (await invoke<boolean>("is_portable")) {
        // Portable .zip: no self-update, so only answer when asked.
        const message = "This portable version doesn't update itself. Download the new .zip from the releases page.";
        setState(manual ? { kind: "error", during: "check", message } : { kind: "idle" });
        return;
      }
      const update = await check();
      if (update) {
        setState({ kind: "available", update });
      } else if (manual) {
        setState({ kind: "upToDate", version: await getVersion() });
      }
    } catch (e) {
      // Offline or GitHub unreachable: only bother the user if they asked.
      setState(manual ? { kind: "error", during: "check", message: errorMessage(e) } : { kind: "idle" });
    }
  }, []);

  const install = useCallback(async (update: Update) => {
    setState({ kind: "installing", percent: null });
    try {
      await flushPendingSaves();
      let total = 0;
      let done = 0;
      await update.downloadAndInstall((event) => {
        if (event.event === "Started") total = event.data.contentLength ?? 0;
        if (event.event === "Progress") {
          done += event.data.chunkLength;
          setState({ kind: "installing", percent: total ? Math.round((done / total) * 100) : null });
        }
      });
      // On Windows the installer closes the app itself; elsewhere restart into the new version.
      await relaunch();
    } catch (e) {
      setState({ kind: "error", during: "install", message: errorMessage(e) });
    }
  }, []);

  const dismiss = useCallback(() => setState({ kind: "idle" }), []);

  // Quiet check at startup.
  useEffect(() => {
    void checkNow(false);
  }, [checkNow]);

  return { state, checkNow, install, dismiss };
}
