// The open repository: opening and re-reading it, its worktree status, branches and log key, and what went wrong.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, ApiError, inTauri, onRepoChanged, pickFolder } from "../api/commands";
import type { GitInfo, OpInfo, RefsList, RepoState, WorktreeStatus } from "../api/types";
import { dirOf, treeOrder } from "../components/FileRow";
import { t, tr } from "../i18n";
import { notify, type NoteSpec } from "../notify";
import { rememberRepo, settings } from "../settings";

export const msgOf = (e: unknown) => (e instanceof ApiError ? e.message : String(e));
export type Say = (msg: string | NoteSpec, op?: OpInfo) => void;

const LAST_REPO = "strand.lastRepo";

function readLast(): string | null {
  try {
    return localStorage.getItem(LAST_REPO);
  } catch {
    return null;
  }
}
function writeLast(p: string | null) {
  try {
    if (p) localStorage.setItem(LAST_REPO, p);
    else localStorage.removeItem(LAST_REPO);
  } catch {
    /* Never mind if it can't be saved; open it manually next time */
  }
}

export function useRepository({
  say,
  confirmLeave,
  onOpened,
  showConsole,
}: {
  say: Say;
  /** Ask about what leaving the current repository would lose */
  confirmLeave: () => Promise<boolean>;
  /** Another repository was opened: drop everything that belongs to the previous one */
  onOpened: () => void;
  showConsole: () => void;
}) {
  const [git, setGit] = useState<GitInfo | null>(null);
  const [repo, setRepo] = useState<RepoState | null>(null);
  const repoRef = useRef(repo);
  repoRef.current = repo;
  /** Raised by every open, so answers about the previous repository are dropped */
  const repoGen = useRef(0);
  const [error, setError] = useState<string | null>(null);
  // A folder Git refused to open because another user owns it: offered "trust and open"
  const [trustAsk, setTrustAsk] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  /** Launching: the repository chosen by the startup setting is still opening, so the welcome page isn't shown yet */
  const [booting, setBooting] = useState(true);
  // Each open or refresh gets a new key, which clears the log cache
  const [logKey, setLogKey] = useState<string | null>(null);
  const [status, setStatus] = useState<WorktreeStatus | null>(null);
  /** Bumped each time the worktree status is read again */
  const [worktreeRead, setWorktreeRead] = useState(0);
  const [refs, setRefs] = useState<RefsList | null>(null);
  const openedRef = useRef(onOpened);
  openedRef.current = onOpened;
  const consoleRef = useRef(showConsole);
  consoleRef.current = showConsole;

  const renewLog = useCallback((path: string) => setLogKey(`${path}#${Date.now()}`), []);
  /** Take a new state of the repository and read its log again */
  const show = useCallback(
    (st: RepoState) => {
      setRepo(st);
      renewLog(st.path);
    },
    [renewLog],
  );
  const worktreePaths = useMemo(() => [...new Set([...(status?.changes.map((c) => c.path) ?? []), ...(status?.untracked ?? [])])], [status]);
  const directoryChanges = useMemo(() => {
    const dirs = new Map<string, string[]>();
    for (const path of treeOrder(worktreePaths, (p) => p)) {
      for (let dir = dirOf(path); dir; dir = dirOf(dir.slice(0, -1))) {
        const paths = dirs.get(dir);
        if (paths) paths.push(path);
        else dirs.set(dir, [path]);
      }
    }
    return dirs;
  }, [worktreePaths]);
  const refreshStatus = useCallback(() => {
    const gen = repoGen.current;
    api.statusGet().then((value) => {
      if (gen !== repoGen.current) return;
      setStatus(value);
      setWorktreeRead((n) => n + 1);
    }, (e) => gen === repoGen.current && setError(msgOf(e)));
  }, []);

  const refreshRefs = useCallback(() => {
    const gen = repoGen.current;
    api.refsList().then(
      (r) => gen === repoGen.current && setRefs(r),
      (e) => gen === repoGen.current && setError(msgOf(e)),
    );
  }, []);
  const open = useCallback(async (path: string) => {
    // Switching repositories closes the file tabs and the terminals: unsaved edits and running programs would be lost
    if (!(await confirmLeave())) return;
    const gen = ++repoGen.current;
    setBusy(true);
    setError(null);
    setTrustAsk(null);
    try {
      const st = await api.repoOpen(path);
      if (gen !== repoGen.current) return;
      rememberRepo(st.path, st.name);
      setRepo(st);
      openedRef.current();
      setStatus(null);
      setRefs(null);
      renewLog(st.path);
      writeLast(path);
      void api.sessionRegister(st.path).catch(() => {});
      api.statusGet().then(
        (v) => gen === repoGen.current && setStatus(v),
        (e) => gen === repoGen.current && setError(msgOf(e)),
      );
      api.refsList().then(
        (r) => gen === repoGen.current && setRefs(r),
        (e) => gen === repoGen.current && setError(msgOf(e)),
      );
    } catch (e) {
      if (gen !== repoGen.current) return;
      const trust = e instanceof ApiError ? (e.detail as { trust?: unknown } | undefined)?.trust : undefined;
      setTrustAsk(typeof trust === "string" ? trust : null);
      setError(e instanceof ApiError ? e.message : String(e));
      writeLast(null);
    } finally {
      if (gen === repoGen.current) setBusy(false);
    }
  }, [confirmLeave, renewLog]);

  useEffect(() => {
    const startup = settings().startup;
    // Restoring is asked for even when it's off: it also clears the records of windows that are gone
    Promise.all([api.gitCheck(), api.launchPath(), api.sessionRestore(startup === "windows").catch(() => null)]).then(([g, launch, restored]) => {
      setGit(g);
      // The repository from the launch arguments first; then, by the startup setting, the windows the last session
      // left open (the others reopen in their own windows) or the last opened repository; else the welcome page
      const last = startup === "welcome" ? null : (restored ?? readLast() ?? (inTauri ? null : "/示例/strand-app"));
      const target = launch ?? last;
      if (g.ok && target) void open(target).finally(() => setBooting(false));
      else setBooting(false);
    });
  }, [open]);

  // Add the folder to Git's safe.directory, then open it
  const trustAndOpen = async (path: string) => {
    try {
      await api.trustFolder(path);
      setTrustAsk(null);
      await open(path);
    } catch (e) {
      setError(msgOf(e));
    }
  };

  const choose = async () => {
    const p = await pickFolder();
    if (p) open(p);
  };

  const reload = useCallback(async () => {
    const gen = repoGen.current;
    setBusy(true);
    try {
      const st = await api.repoReload();
      if (gen !== repoGen.current) return;
      show(st);
      refreshStatus();
      refreshRefs();
    } catch (e) {
      if (gen === repoGen.current) setError(msgOf(e));
    } finally {
      if (gen === repoGen.current) setBusy(false);
    }
  }, [refreshStatus, refreshRefs, show]);

  /** An operation finished. When commits and refs are unchanged (e.g. a fetch with nothing new), keepLog leaves the log alone, so the list and filters being viewed aren't interrupted */
  const done = useCallback(
    (st: RepoState, message: string | NoteSpec, op?: OpInfo, keepLog?: boolean) => {
      if (keepLog) setRepo(st);
      else show(st);
      refreshRefs();
      refreshStatus();
      if (message) say(message, op);
    },
    [refreshRefs, refreshStatus, say, show],
  );
  /** An operation failed. The repository may have changed all the same (e.g. a merge stopped on conflicts), so re-read it */
  const failed = useCallback(
    (message: string) => {
      if (message) setError(message);
      void reload();
    },
    [reload],
  );

  // With a repository open, errors become red balloons that stay until closed, the console one click away
  useEffect(() => {
    if (!error || !repo) return;
    const text = tr(error);
    notify({
      kind: "error",
      title: text,
      actions: [
        ...(trustAsk ? [{ label: t("信任并打开"), run: () => void trustAndOpen(trustAsk) }] : []),
        { label: t("查看控制台"), run: () => consoleRef.current() },
        { label: t("复制"), run: () => void navigator.clipboard.writeText(text).catch(() => {}) },
      ],
    });
    setError(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [error, repo, trustAsk]);

  return {
    git, repo, setRepo, repoRef, repoGen, error, setError, trustAsk, busy, booting, logKey, renewLog, show, status, worktreeRead, refs,
    worktreePaths, directoryChanges, refreshStatus, refreshRefs, open, trustAndOpen, choose, reload, done, failed,
  };
}
export type Repository = ReturnType<typeof useRepository>;

/** Changes pushed by file watching: refs changed → refresh the log; worktree changed → refresh the commit panel and the worktree diff being viewed */
export function useRepoWatch({ repo, setRepo, repoGen, setError, renewLog, refreshStatus, refreshRefs }: Repository, on: { oplog: () => void; shelves: () => void; worktree: () => void }) {
  const onRef = useRef(on);
  onRef.current = on;
  // Right after Strand's own write the core layer sees no change and doesn't re-read, so the log isn't fetched again
  const refresh = useCallback(async () => {
    const gen = repoGen.current;
    try {
      const { state: st, changed } = await api.repoRefresh();
      if (gen !== repoGen.current) return;
      setRepo(st);
      if (changed) renewLog(st.path);
      else onRef.current.oplog();
      refreshStatus();
      refreshRefs();
    } catch (e) {
      if (gen === repoGen.current) setError(msgOf(e));
    }
  }, [repoGen, setRepo, setError, renewLog, refreshStatus, refreshRefs]);
  const path = repo?.path;
  useEffect(() => {
    if (!path) return;
    return onRepoChanged((scopes) => {
      if (scopes.includes("refs")) void refresh();
      else if (scopes.includes("status")) {
        refreshStatus();
        // Files changed by the latest step were changed elsewhere: that step must show as not undoable on the timeline (spec §16)
        onRef.current.oplog();
        onRef.current.worktree();
      }
      // Stash or shelf changed elsewhere (e.g. git stash on the command line): refresh only these two lists (re-reading the repository refreshes them too)
      if (!scopes.includes("refs") && (scopes.includes("stash") || scopes.includes("shelf"))) onRef.current.shelves();
    });
  }, [path, refresh, refreshStatus]);
}
