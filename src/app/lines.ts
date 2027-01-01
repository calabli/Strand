// Single lines of worktree changes: which ones are checked for the commit, and rolling one back.

import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api/commands";
import type { WorktreeStatus } from "../api/types";
import { useRollbackPlan, type RollbackControls } from "../components/lineRollback";
import { isDirty, useDirty } from "../editState";
import { t, tr } from "../i18n";
import { notify } from "../notify";
import { msgOf, type Repository, type Say } from "./repository";

/** Line checks (spec §4.3, §10.1): path → unchecked lines, all changed lines, and the changed line count when recorded; reset to all checked when the file content changes */
export function useLineSelection(status: WorktreeStatus | null) {
  const [lineSel, setLineSel] = useState<Record<string, { excluded: string[]; all: string[]; sig: string; stamp?: string }>>({});
  const sigOf = (path: string) => {
    const c = status?.changes.find((x) => x.path === path);
    return c ? `${c.added}/${c.deleted}` : "";
  };
  useEffect(() => {
    setLineSel((m) => {
      const n = Object.fromEntries(Object.entries(m).filter(([p, v]) => sigOf(p) === v.sig));
      return Object.keys(n).length === Object.keys(m).length ? m : n;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [status]);
  const toggleLines = (path: string, keys: string[], on: boolean, all: string[], stamp?: string) =>
    setLineSel((m) => {
      // Checks made on other content don't carry over: they are positions in that diff
      const cur = new Set(m[path] && m[path].stamp === stamp ? m[path].excluded : []);
      for (const k of keys) {
        if (on) cur.delete(k);
        else cur.add(k);
      }
      const n = { ...m };
      if (cur.size === 0) delete n[path];
      else n[path] = { excluded: [...cur], all, sig: sigOf(path), stamp };
      return n;
    });

  /** Check all lines of a file again */
  const clearLines = (path: string) =>
    setLineSel((m) => {
      const n = { ...m };
      delete n[path];
      return n;
    });
  /** The diff shown was read again: forget checks made on different content */
  const syncStamp = useCallback(
    (path: string, stamp: string) =>
      setLineSel((m) => {
        if (!m[path] || m[path].stamp === stamp) return m;
        const n = { ...m };
        delete n[path];
        return n;
      }),
    [],
  );
  return { lineSel, toggleLines, clearLines, syncStamp };
}
export type LineSelection = ReturnType<typeof useLineSelection>;

/** Rolling back single lines of the worktree file at `path` (null: none is shown, or it can't be now) */
export function useLineRollback(
  { repo, repoRef, worktreeRead, refreshStatus }: Repository,
  path: string | null,
  { clearLines, say, onChanged }: { clearLines: (path: string) => void; say: Say; /** The file was written, or may have been */ onChanged: (path: string) => void },
): RollbackControls | undefined {
  const dirty = useDirty();
  const plan = useRollbackPlan(path, `${repo?.path ?? ""}:${worktreeRead}`);
  const [rollbackBusy, setRollbackBusy] = useState(false);
  const rollingBack = useRef(false);
  return repo && path && plan ? {
    ...plan,
    busy: rollbackBusy || dirty.includes(path),
    apply: async (line) => {
      if (rollingBack.current || isDirty(path)) return null;
      rollingBack.current = true;
      setRollbackBusy(true);
      try {
        const result = await api.rollbackLine(repo.path, path, plan.stamp, line.index);
        if (repoRef.current?.path !== repo.path) return null;
        clearLines(path);
        say(t("已回退这一行"), result.op);
        return result.result;
      } catch (e) {
        notify({ kind: "error", title: t("回退这一行失败"), body: tr(msgOf(e)) });
        return null;
      } finally {
        rollingBack.current = false;
        setRollbackBusy(false);
        if (repoRef.current?.path === repo.path) {
          refreshStatus();
          onChanged(path);
        }
      }
    },
  } : undefined;
}
