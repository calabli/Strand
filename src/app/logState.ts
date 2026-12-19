// The log being viewed: filter conditions, the selected commit or commits and what can be done with them, and moving
// the selection (keys, jumps, after a refresh).

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api/commands";
import type { Cap, Commit, CommitCaps } from "../api/types";
import { useLog } from "../api/useLog";
import { EMPTY_UI, toFilter, type LogUi } from "../components/LogFilterBar";
import { t, tr } from "../i18n";

export function useLogState({
  logKey,
  repoState,
  onShowLog,
}: {
  logKey: string | null;
  repoState: string | undefined;
  /** Bring the log to the front */
  onShowLog: () => void;
}) {
  const [selected, setSelected] = useState<Commit | null>(null);
  // Log filter conditions (spec §5.1), kept in the frontend only; cleared when switching repositories
  const [ui, setUi] = useState<LogUi>(EMPTY_UI);
  const query = useMemo(() => ({ filter: toFilter(ui), sort: ui.sort }), [ui]);
  const queryKey = JSON.stringify(query);
  const log = useLog(logKey, query);
  /** Raised to focus the search box */
  const [focusSearch, setFocusSearch] = useState(0);
  // When jumping to another commit after clearing conditions, don't scroll the old selection back into view
  const skipKeep = useRef(false);
  // After a log refresh or jump, wait for that row to load before selecting it (empty id means don't check the id)
  const [selectAfterLoad, setSelectAfterLoad] = useState<{ row: number; id?: string } | null>(null);
  const [jump, setJump] = useState<{ row: number; n: number } | null>(null);
  /** The commit compared with the selected one (spec §10.3) */
  const [compareBase, setCompareBase] = useState<string | null>(null);
  const showLog = useRef(onShowLog);
  showLog.current = onShowLog;

  const clearFilter = useCallback(() => setUi((u) => ({ ...EMPTY_UI, regex: u.regex, caseSensitive: u.caseSensitive })), []);
  const searchLog = () => setFocusSearch(Date.now());
  /** Show only the commits that changed a path */
  const filterPath = (path: string) => {
    setUi((u) => ({ ...u, path }));
    showLog.current();
  };

  /** Clear the filter conditions, jump to a commit, branch or tag in the log and select it; false when not found */
  const locate = useCallback(async (rev: string) => {
    const row = await api.logLocate(rev).catch(() => null);
    if (row == null) return false;
    skipKeep.current = true;
    clearFilter();
    showLog.current();
    setJump({ row, n: Date.now() });
    setSelectAfterLoad({ row });
    return true;
  }, [clearFilter]);

  // Filter conditions changed: scroll to the selected commit if it's still in the results
  const selectedRef = useRef(selected);
  selectedRef.current = selected;
  useEffect(() => {
    if (skipKeep.current) {
      skipKeep.current = false;
      return;
    }
    const c = selectedRef.current;
    if (!c) return;
    let live = true;
    const q = JSON.parse(queryKey) as typeof query;
    api.logLocate(c.id, q.filter, q.sort).then(
      (row) => live && row != null && setJump({ row, n: Date.now() }),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [queryKey]);

  // Availability for the selected commit; with multi-select, whether they can all be cherry-picked
  const [caps, setCaps] = useState<CommitCaps | null>(null);
  const [multi, setMulti] = useState<string[]>([]);
  const multiSet = useMemo(() => new Set(multi), [multi]);
  const [multiPick, setMultiPick] = useState<Cap | null>(null);
  const anchor = useRef<number | null>(null);
  const selId = selected?.id;
  useEffect(() => {
    setCaps(null);
    if (!selId) return;
    let live = true;
    api.commitCaps(selId).then((c) => live && setCaps(c), () => {});
    return () => {
      live = false;
    };
  }, [selId, logKey, repoState]);
  const multiKey = multi.join(",");
  useEffect(() => {
    setMultiPick(null);
    const ids = multiKey ? multiKey.split(",") : [];
    if (ids.length < 2) return;
    let live = true;
    Promise.all(ids.map((id) => api.commitCaps(id))).then(
      (all) => {
        if (!live) return;
        const bad = all.find((c) => !c.cherry_pick.ok);
        setMultiPick(bad ? { ok: false, why: t("有提交不能拣选：{0}", tr(bad.cherry_pick.why)) } : { ok: true });
      },
      () => live && setMultiPick({ ok: false, why: t("读取失败") }),
    );
    return () => {
      live = false;
    };
  }, [multiKey, logKey]);
  // Clear multi-select after a log refresh (the commits may have changed)
  useEffect(() => setMulti([]), [logKey]);
  // Re-read the selected commit after a log refresh: "unpushed", ref labels etc. change after pushing; deselect when the commit is gone (rewritten)
  useEffect(() => {
    const id = selected?.id;
    if (!id) return;
    let live = true;
    api.commitDetail(id).then(
      (d) => live && setSelected((s) => (s?.id === id && JSON.stringify(s) !== JSON.stringify(d.commit) ? d.commit : s)),
      () => live && setSelected((s) => (s?.id === id ? null : s)),
    );
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [logKey]);

  // The row of the selected commit (for ↑ ↓)
  const selRow = useRef<number | null>(null);
  const pick = (c: Commit, row: number, mods: { toggle: boolean; range: boolean }) => {
    selRow.current = row;
    if (mods.range && anchor.current != null) {
      const [a, b] = [Math.min(anchor.current, row), Math.max(anchor.current, row)];
      const ids: string[] = [];
      for (let i = a; i <= b; i++) {
        const r = log.row(i);
        if (r) ids.push(r.commit.id);
      }
      setMulti(ids);
      setSelected(c);
      return;
    }
    anchor.current = row;
    if (mods.toggle) {
      const base = multi.length ? multi : selected ? [selected.id] : [];
      const next = base.includes(c.id) ? base.filter((x) => x !== c.id) : [...base, c.id];
      setMulti(next);
      setSelected(c);
      return;
    }
    setMulti([]);
    setSelected(c);
  };

  /** Select and scroll to a commit: stay in the results if it's in the current filter, otherwise clear the filter conditions */
  const jumpToCommit = useCallback(
    async (id: string) => {
      const row = await api.logLocate(id, query.filter, query.sort).catch(() => null);
      if (row == null) return locate(id);
      setMulti([]);
      setJump({ row, n: Date.now() });
      setSelectAfterLoad({ row, id });
    },
    [query, locate],
  );

  useEffect(() => {
    if (!selectAfterLoad) return;
    const r = log.row(selectAfterLoad.row);
    if (r) selRow.current = selectAfterLoad.row;
    if (r && (!selectAfterLoad.id || r.commit.id === selectAfterLoad.id)) {
      setSelected(r.commit);
      setSelectAfterLoad(null);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `log` is a new object on every render
  }, [selectAfterLoad, log.version, log.row]);

  /** Scroll to row and select it (if not loaded yet, select after it loads) */
  const goRow = (row: number) => {
    if (log.total === 0) return;
    const next = Math.max(0, Math.min(log.total - 1, row));
    setMulti([]);
    selRow.current = next;
    setJump({ row: next, n: Date.now() });
    const r = log.row(next);
    if (r) setSelected(r.commit);
    else setSelectAfterLoad({ row: next });
  };
  /** Select the previous or next commit */
  const step = (d: 1 | -1) => goRow((selRow.current ?? -1) + d);
  /** Another repository was opened */
  const reset = useCallback(() => {
    setSelected(null);
    setCompareBase(null);
    setUi(EMPTY_UI);
  }, []);

  return {
    log, ui, setUi, queryKey, focusSearch, searchLog, filterPath, clearFilter, selected, setSelected, caps, multi, multiSet, setMulti, multiPick, compareBase, setCompareBase,
    jump, locate, jumpToCommit, selectAfterLoad: setSelectAfterLoad, pick, goRow, step, reset,
  };
}
export type LogState = ReturnType<typeof useLogState>;
