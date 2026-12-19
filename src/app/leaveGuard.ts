// Asking before something would be lost: files with unsaved edits and programs running in the terminals, before a tab,
// the window or the repository closes, Strand quits, or it restarts for an update.

import { useCallback, useEffect, useRef } from "react";
import { api, inTauri } from "../api/commands";
import type { useDialog } from "../components/Dialog";
import { dirtyPaths, setDirty } from "../editState";
import { t } from "../i18n";

export function useLeaveGuard(ask: ReturnType<typeof useDialog>[1]) {
  /** Ask before throwing away unsaved edits in these files; resolves true when there are none or the user agrees, false when canceled */
  const confirmDiscard = useCallback(
    (paths: string[], keep = false) =>
      new Promise<boolean>((resolve) => {
        if (!paths.length) return resolve(true);
        ask({
          title: t("放弃没保存的修改？"),
          message: t("这些文件有没保存的修改，继续的话修改会丢掉。"),
          items: paths,
          confirm: t("放弃修改"),
          danger: true,
          onSubmit: () => {
            // Installing an update can still fail and leave the edits open: they stay marked as unsaved then
            if (!keep) paths.forEach((p) => setDirty(p, false));
            resolve(true);
          },
          onCancel: () => resolve(false),
        });
      }),
    [ask],
  );
  /** Ask before ending programs running in terminals (names shown); resolves true when the user agrees */
  const confirmEnd = useCallback(
    (names: string[], one = false) =>
      new Promise<boolean>((resolve) => {
        if (!names.length) return resolve(true);
        ask({
          title: t("结束正在运行的程序？"),
          message: one ? t("这个终端里还有程序在运行，关闭的话它会被结束。") : t("终端里还有程序在运行，继续的话它们会被结束。"),
          items: names,
          confirm: one ? t("结束并关闭") : t("结束程序"),
          danger: true,
          onSubmit: () => resolve(true),
          onCancel: () => resolve(false),
        });
      }),
    [ask],
  );
  /** Before quitting, switching repositories or restarting for an update: unsaved edits, then running terminal programs */
  const confirmLeave = useCallback(async (keep = false) => {
    if (!(await confirmDiscard(dirtyPaths(), keep))) return false;
    const busy = await api.termBusy().catch(() => []);
    return confirmEnd(busy.map((b) => b.name));
  }, [confirmDiscard, confirmEnd]);
  // Quitting (⌘Q, the Dock): ask about unsaved edits first, then quit
  useEffect(() => {
    if (!inTauri) return;
    let off: (() => void) | undefined;
    let live = true;
    import("@tauri-apps/api/event").then(({ listen }) =>
      listen("quit_requested", async () => {
        if (await confirmLeave()) void api.appQuit();
      }).then((f) => (live ? (off = f) : f())),
    );
    return () => {
      live = false;
      off?.();
    };
  }, [confirmLeave]);
  // Closing the window with unsaved edits or running terminal programs asks first
  const leaveOk = useRef(false);
  useEffect(() => {
    if (!inTauri) return;
    let off: (() => void) | undefined;
    let live = true;
    import("@tauri-apps/api/window").then(({ getCurrentWindow }) =>
      getCurrentWindow()
        .onCloseRequested(async (e) => {
          // Tauri waits for this handler and closes unless it prevented it; closing again after agreeing comes back here, so remember the answer
          if (leaveOk.current) return;
          const d = dirtyPaths();
          const busy = await api.termBusy().catch(() => []);
          if (!d.length && !busy.length) return;
          e.preventDefault();
          if ((await confirmDiscard(d)) && (await confirmEnd(busy.map((b) => b.name)))) {
            leaveOk.current = true;
            void api.windowClose();
          }
        })
        .then((f) => (live ? (off = f) : f())),
    );
    return () => {
      live = false;
      off?.();
    };
  }, [confirmDiscard, confirmEnd]);

  // Installing an update restarts Strand (and on Windows ends its other windows): the same questions as quitting
  const confirmUpdate = async () => {
    const others = await api.updateClosesWindows().catch(() => []);
    if (others.length) {
      const ok = await new Promise<boolean>((resolve) =>
        ask({
          title: t("关闭其他 Strand 窗口？"),
          message: t("安装更新会关闭这些仓库的窗口，里面没保存的修改会丢掉，正在运行的程序会结束。先去保存好再继续。"),
          items: others,
          confirm: t("继续安装"),
          danger: true,
          onSubmit: () => resolve(true),
          onCancel: () => resolve(false),
        }),
      );
      if (!ok) return false;
    }
    return confirmLeave(true);
  };

  return { confirmUpdate, confirmDiscard, confirmEnd, confirmLeave };
}
