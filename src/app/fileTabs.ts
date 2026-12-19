// The files open in the middle, one tab each: opening, closing, pinning and reordering them, and which ones were closed.

import { useCallback, useRef, useState } from "react";
import { isDirty } from "../editState";

/** One file open in the middle: where to jump (from search results) and whether the change chain opens with it */
export type FileTab = { path: string; pinned?: boolean; at: { line: number; rev: string | null; anchor?: string; find?: { text: string; regex: boolean; caseSensitive: boolean } | null; n: number } | null; chain: boolean };
/** Open file tabs at most; past this the least recently shown closes */
const MAX_FILE_TABS = 15;

/** `setTab` switches the middle between its tabs (log, file…); it's called with a function of the current one */
export function useFileTabs<T extends string>(setTab: (f: (tab: T | "file" | "log") => T | "file" | "log") => void) {
  /** Files open in the middle, one tab each (like an IDE's editor tabs); each keeps its own state while another is shown */
  const [files, setFiles] = useState<FileTab[]>([]);
  const filesRef = useRef(files);
  filesRef.current = files;
  /** The file tab shown when the "file" tab is active */
  const [fileOpen, setFileOpen] = useState<string | null>(null);
  /** When each file tab was last shown: closing the active tab returns to the most recent one, and past the limit the least recent closes */
  const fileUsed = useRef(new Map<string, number>());
  const showFile = useCallback((p: string) => {
    fileUsed.current.set(p, Date.now());
    setFileOpen(p);
    setTab(() => "file");
  }, [setTab]);
  const openFile = useCallback(
    (p: string, at?: Omit<NonNullable<FileTab["at"]>, "n">, history = false) => {
      const jump = at ? { ...at, n: Date.now() } : null;
      const fs = filesRef.current;
      const i = fs.findIndex((f) => f.path === p);
      let next: FileTab[];
      if (i >= 0) {
        next = [...fs];
        next[i] = { ...fs[i], at: jump ?? fs[i].at, chain: history || fs[i].chain };
      } else {
        // A new tab goes right of the one being shown
        const from = fs.findIndex((f) => f.path === fileOpenRef.current);
        next = [...fs];
        next.splice(from >= 0 ? from + 1 : fs.length, 0, { path: p, at: jump, chain: history });
        if (next.length > MAX_FILE_TABS) {
          const used = fileUsed.current;
          const oldest = next.filter((f) => f.path !== p && !f.pinned && !isDirty(f.path)).sort((a, b) => (used.get(a.path) ?? 0) - (used.get(b.path) ?? 0))[0];
          if (oldest) {
            used.delete(oldest.path);
            closedRef.current = [...closedRef.current.filter((c) => c !== oldest.path), oldest.path].slice(-30);
            next = next.filter((f) => f !== oldest);
          }
        }
      }
      filesRef.current = next;
      setFiles(next);
      showFile(p);
    },
    [showFile],
  );
  const fileOpenRef = useRef(fileOpen);
  fileOpenRef.current = fileOpen;
  /** Recently closed file tabs, most recent last (⇧⌘T reopens, ⌘E lists them) */
  const closedRef = useRef<string[]>([]);
  /** Pin or unpin a file tab: pinned tabs sit on the left, aren't closed by "close others / all" or the tab limit */
  const pinFile = (p: string, pinned: boolean) =>
    setFiles((fs) => {
      const tab = fs.find((f) => f.path === p);
      if (!tab) return fs;
      const rest = fs.filter((f) => f !== tab);
      const n = rest.filter((f) => f.pinned).length;
      rest.splice(n, 0, { ...tab, pinned });
      return rest;
    });
  /** Close file tabs; when the shown one closes, show the most recently used of the rest, or go back to the log */
  const closeFiles = useCallback(
    (paths: string[]) => {
      const gone = new Set(paths);
      const fs = filesRef.current;
      const rest = fs.filter((f) => !gone.has(f.path));
      gone.forEach((p) => fileUsed.current.delete(p));
      const closed = fs.filter((f) => gone.has(f.path)).map((f) => f.path);
      closedRef.current = [...closedRef.current.filter((c) => !gone.has(c)), ...closed].slice(-30);
      filesRef.current = rest;
      setFiles(rest);
      const cur = fileOpenRef.current;
      if (cur && gone.has(cur)) {
        const used = fileUsed.current;
        const back = [...rest].sort((a, b) => (used.get(b.path) ?? 0) - (used.get(a.path) ?? 0))[0];
        setFileOpen(back?.path ?? null);
        if (!back) setTab((tb) => (tb === "file" ? "log" : tb));
      }
    },
    [setTab],
  );
  /** Move a tab next to another: after it when it's to the right, before it when it's to the left */
  const moveFile = (from: string, to: string) =>
    setFiles((fs) => {
      const moving = fs.find((g) => g.path === from);
      if (!moving) return fs;
      const rest = fs.filter((g) => g !== moving);
      const at = rest.findIndex((g) => g.path === to);
      rest.splice(fs.indexOf(moving) < fs.findIndex((g) => g.path === to) ? at + 1 : at, 0, moving);
      return rest;
    });
  /** Open the last closed file again */
  const reopen = () => {
    const last = closedRef.current[closedRef.current.length - 1];
    if (!last) return;
    closedRef.current = closedRef.current.slice(0, -1);
    openFile(last);
  };
  /** Another repository was opened: forget the open and the closed tabs */
  const reset = useCallback(() => {
    filesRef.current = [];
    setFiles([]);
    setFileOpen(null);
    fileUsed.current.clear();
    closedRef.current = [];
  }, []);

  return { files, fileOpen, fileOpenRef, fileUsed, closedRef, showFile, openFile, pinFile, moveFile, closeFiles, reopen, reset };
}
export type FileTabs = ReturnType<typeof useFileTabs>;
