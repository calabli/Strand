// The diff tabs in the middle: opening, reading and closing them, and stepping through the files of one commit,
// comparison, shelf entry or folder.

import { useCallback, useEffect, useRef, useState } from "react";
import { api, wholeFile } from "../api/commands";
import type { Commit, FileDiff } from "../api/types";
import { treeOrder } from "../components/FileRow";
import { settings } from "../settings";
import { diffKey, type DiffTarget } from "./diffTarget";
import { msgOf, type Repository } from "./repository";

/** Open diff tabs at most */
const MAX_DIFF_TABS = 10;

/** `setTab` switches the middle between its tabs; it's called with a function of the current one */
export function useDiffTabs<T extends string>({ directoryChanges, worktreePaths }: Pick<Repository, "directoryChanges" | "worktreePaths">, setTab: (f: (tab: T | "diff" | "log") => T | "diff" | "log") => void) {
  const [target, setTarget] = useState<DiffTarget | null>(null);
  const targetRef = useRef(target);
  targetRef.current = target;
  const diffRequest = useRef(0);
  /** Open diff tabs (like file tabs); target is the one shown */
  const [diffTabs, setDiffTabs] = useState<DiffTarget[]>([]);
  const [diff, setDiff] = useState<{ data: FileDiff | null; loading: boolean; error: string | null; pickKeys?: Map<string, string>; pickStamp?: string }>({
    data: null,
    loading: false,
    error: null,
  });

  const loadDiff = useCallback((t: DiffTarget, quiet = false) => {
    // A quiet reload can be called from an editor that just finished saving after the user changed files.
    if (quiet && targetRef.current !== t) return;
    const request = ++diffRequest.current;
    const update: typeof setDiff = (result) => {
      if (request === diffRequest.current) setDiff(result);
    };
    update((d) => ({ data: quiet ? d.data : null, loading: !quiet, error: null, pickKeys: quiet ? d.pickKeys : undefined, pickStamp: quiet ? d.pickStamp : undefined }));
    if (t.kind === "worktree") {
      // Worktree: show the whole file; line checks are recorded per block with 3 lines of context (the core layer finds lines the same way when committing),
      // so also fetch a diff with 3 lines of context and map each changed line by line number to its "block:line" there
      Promise.all([api.diffWorktree(t.path), wholeFile((c) => api.diffWorktree(t.path, false, c))]).then(
        ([short, full]) => {
          const pickKeys = new Map<string, string>();
          short.hunks.forEach((h, i) =>
            h.lines.forEach((l, j) => {
              if (l.kind === "del" && l.old_no) pickKeys.set(`d:${l.old_no}`, `${i}:${j}`);
              if (l.kind === "add" && l.new_no) pickKeys.set(`a:${l.new_no}`, `${i}:${j}`);
            }),
          );
          update({ data: full, loading: false, error: null, pickKeys, pickStamp: short.stamp });
        },
        (e) => update({ data: null, loading: false, error: msgOf(e) }),
      );
      return;
    }
    const p =
      t.kind === "texts"
        ? t.left.text === null || t.right.text === null
          ? Promise.resolve({ path: t.path, binary: true, hunks: [], truncated: false })
          : api.textDiff(t.left.text, t.right.text, t.path)
        : t.kind === "compare"
          ? wholeFile((c) => api.diffCompare(t.from, t.to, t.path, c))
          : t.kind === "shelf"
            ? wholeFile((c) => api.shelfDiff(t.id, t.path, c))
            : wholeFile((c) => api.diffCommit(t.id, t.path, c));
    p.then(
      (data) => update({ data, loading: false, error: null }),
      (e) => update({ data: null, loading: false, error: msgOf(e) }),
    );
  }, []);

  /** Open a diff in its own tab, or show it again when already open. replace: show it in the current diff tab instead
   * (stepping through the files of one commit with ⌥← ⌥→ stays in one tab) */
  const openDiff = (t: DiffTarget, replace = false) => {
    const k = diffKey(t);
    setDiffTabs((ts) => {
      if (ts.some((x) => diffKey(x) === k)) {
        return t.kind === "worktree" && t.directory ? ts.map((x) => (diffKey(x) === k ? t : x)) : ts;
      }
      const at = target ? ts.findIndex((x) => diffKey(x) === diffKey(target)) : -1;
      if (replace && at >= 0) return ts.map((x, i) => (i === at ? t : x));
      const next = [...ts];
      next.splice(at >= 0 ? at + 1 : ts.length, 0, t);
      // At most 10: drop the oldest other one
      if (next.length <= MAX_DIFF_TABS) return next;
      const drop = next.findIndex((x) => x !== t);
      return next.filter((_, i) => i !== drop);
    });
    setTarget(t);
    setTab(() => "diff");
    loadDiff(t);
  };
  /** Close diff tabs; when the shown one closes, show its neighbour, or go back to the log when none is left */
  const closeDiffs = (gone: DiffTarget[]) => {
    const keys = new Set(gone.map(diffKey));
    const rest = diffTabs.filter((x) => !keys.has(diffKey(x)));
    setDiffTabs(rest);
    if (target && keys.has(diffKey(target))) {
      const i = diffTabs.findIndex((x) => diffKey(x) === diffKey(target));
      const next = rest[Math.min(i, rest.length - 1)];
      if (next) {
        setTarget(next);
        loadDiff(next);
      } else {
        diffRequest.current++;
        setTarget(null);
        setTab((tb) => (tb === "diff" ? "log" : tb));
      }
    }
  };

  // The diff tab switches between files in one group (extension of spec §10.1): the same commit, the same comparison, the same shelf entry, worktree changes
  const [siblings, setSiblings] = useState<{ key: string; paths: string[] } | null>(null);
  const groupKey = !target ? "" : target.kind === "commit" ? `c:${target.id}` : target.kind === "compare" ? `p:${target.from}:${target.to}` : target.kind === "shelf" ? `s:${target.id}` : target.kind === "texts" ? "x" : "w";
  useEffect(() => {
    if (!target || target.kind === "worktree" || target.kind === "texts") return;
    if (siblings?.key === groupKey) return;
    let live = true;
    const order = (paths: string[]) => (settings().groupByDir ? treeOrder(paths, (p) => p) : paths);
    const p =
      target.kind === "commit"
        ? api.commitDetail(target.id).then((d) => d.files.map((f) => f.path))
        : target.kind === "compare"
          ? api.compare(target.from, target.to).then((c) => c.files.map((f) => f.path))
          : api.shelfFiles(target.id).then((fs) => fs.map((f) => f.path));
    p.then((paths) => live && setSiblings({ key: groupKey, paths: order(paths) }), () => {});
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [groupKey]);
  const scopedPaths = target?.kind === "worktree" && target.directory ? directoryChanges.get(target.directory) ?? [] : null;
  const filesInGroup = target?.kind === "texts" ? [] : target?.kind === "worktree" ? scopedPaths ?? worktreePaths : siblings?.key === groupKey ? siblings.paths : [];
  const fileIndex = target ? filesInGroup.indexOf(target.path) : -1;
  const fileNav =
    target && ((fileIndex >= 0 && filesInGroup.length > 1) || (fileIndex < 0 && scopedPaths?.length))
      ? {
          at: fileIndex,
          total: filesInGroup.length,
          go: (d: number) => {
            // The current file may have become clean since this folder tab was opened.
            const count = filesInGroup.length;
            const next = fileIndex < 0 ? (d > 0 ? 0 : count - 1) : (fileIndex + d + count) % count;
            openDiff({ ...target, path: filesInGroup[next] }, true);
          },
        }
      : null;

  /** ⌘D: open the selected commit's first file (in list order) in the diff tab, then switch files with ⌥← ⌥→ */
  const openFirstFile = (c: Commit) =>
    api.commitDetail(c.id).then(
      (d) => {
        const paths = d.files.map((f) => f.path);
        const first = (settings().groupByDir ? treeOrder(paths, (p) => p) : paths)[0];
        if (first) openDiff({ kind: "commit", id: c.id, path: first });
      },
      () => {},
    );
  /** Read the worktree diff shown again, if one is (and it's of this file, when given) */
  const reloadWorktree = (path?: string) => {
    const shown = targetRef.current;
    if (shown?.kind === "worktree" && (path === undefined || shown.path === path)) loadDiff(shown, true);
  };
  /** Another repository was opened */
  const reset = useCallback(() => {
    diffRequest.current++;
    setTarget(null);
    setDiffTabs([]);
  }, []);

  return { target, diffTabs, diff, fileNav, openDiff, openFirstFile, closeDiffs, loadDiff, reloadWorktree, reset };
}
export type DiffTabs = ReturnType<typeof useDiffTabs>;
