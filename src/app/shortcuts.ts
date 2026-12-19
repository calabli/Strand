// Keyboard shortcuts of the main window. Each group is a listener of its own, on only while it applies.

import { useEffect, useRef } from "react";
import { api } from "../api/commands";
import type { Commit } from "../api/types";
import { isMac } from "../components/format";
import { matches } from "../keymap";
import { zoomKey } from "../zoom";
import type { LogState } from "./logState";
import type { Operations } from "./operations";

/** Listen for keys on the window while `on`; the latest handler is called */
export function useKeydown(on: boolean, handler: (e: KeyboardEvent) => void) {
  const ref = useRef(handler);
  ref.current = handler;
  useEffect(() => {
    if (!on) return;
    const key = (e: KeyboardEvent) => ref.current(e);
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [on]);
}

/** A dialog, palette or menu is open and gets the keys first */
export const overlayOpen = () => !!document.querySelector(".modal-back, .palette, .menu");

/** ⌘, settings and zooming, always; the command palette (⌘K) and the terminal with a repository open */
export function useAppKeys(hasRepo: boolean, on: { settings: () => void; palette: () => void; terminal: () => void }) {
  useKeydown(true, (e) => {
    if (e.defaultPrevented) return;
    if (matches(e, "settings")) {
      e.preventDefault();
      on.settings();
      return;
    }
    if (zoomKey(e)) return;
    if (!hasRepo) return;
    if (matches(e, "palette")) {
      e.preventDefault();
      on.palette();
    }
    if (matches(e, "terminal") && !overlayOpen()) {
      e.preventDefault();
      on.terminal();
    }
  });
}

/** In the log: search (⌘F), open the selected commit's diff (⌘D), ↑ ↓ previous and next commit, → ← parent and child, F2 reword (spec §5.4, §12.3) */
export function useLogKeys(on: boolean, { selected, multi, caps, step, jumpToCommit, searchLog }: LogState, { commits }: Operations, openFirstFile: (c: Commit) => void) {
  useKeydown(on, (e) => {
    if (matches(e, "searchLog")) {
      e.preventDefault();
      searchLog();
      return;
    }
    const at = e.target as HTMLElement;
    const one = selected && multi.length < 2 ? selected : null;
    if (matches(e, "openDiff") && !at.closest("input, textarea, [contenteditable=true]")) {
      if (one) {
        e.preventDefault();
        openFirstFile(one);
      }
      return;
    }
    if (e.metaKey || e.ctrlKey || e.altKey || at.closest("input, textarea, [contenteditable=true], [role=dialog], .menu, .picker")) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      step(e.key === "ArrowDown" ? 1 : -1);
      return;
    }
    if (!one) return;
    if (e.key === "ArrowRight" && caps?.parent) {
      e.preventDefault();
      void jumpToCommit(caps.parent);
    } else if (e.key === "ArrowLeft" && caps?.child) {
      e.preventDefault();
      void jumpToCommit(caps.child);
    } else if (e.key === "F2" && caps?.reword.ok) {
      e.preventDefault();
      commits.reword(one);
    }
  });
}

/** ⌘W closes the tab shown, and on macOS the window when `closeTab` finds none; ⇧⌘T reopens the last closed file */
export function useTabKeys(hasRepo: boolean, { closeTab, reopen }: { closeTab: () => boolean; reopen: () => void }) {
  useKeydown(true, (e) => {
    const close = matches(e, "closeTab");
    if (!close && !matches(e, "reopenTab")) return;
    if (overlayOpen()) return;
    if (close) {
      e.preventDefault();
      // Closing the window with ⌘W is a macOS habit; on Windows and Linux Ctrl+W only closes tabs, so a stray press can't close the app
      if (!closeTab() && isMac) void api.windowClose();
    } else if (hasRepo) {
      e.preventDefault();
      reopen();
    }
  });
}

/** ⌘Z undo, ⇧⌘Z redo of Git operations (left to input boxes inside inputs; the conflict view has its own undo) */
export function useUndoKeys(on: boolean, { oplog }: Operations) {
  useKeydown(on, (e) => {
    const redo = matches(e, "redo");
    if (!redo && !matches(e, "undo")) return;
    if ((e.target as HTMLElement).closest("input, textarea, [contenteditable=true], [role=dialog]")) return;
    e.preventDefault();
    if (redo) oplog.redo();
    else oplog.undo();
  });
}
