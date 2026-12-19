// Git operations on the open repository, with what they share: after each one the repository is read again, the result
// is reported and can be undone.

import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api/commands";
import type { Hosting, OpInfo, RepoState, Submodule } from "../api/types";
import { useBisect } from "../components/BisectBar";
import { useBranchOps } from "../components/branchOps";
import { useCommitOps } from "../components/commitOps";
import type { useDialog } from "../components/Dialog";
import { useOplog } from "../components/oplog";
import { useRebase } from "../components/RebaseWindow";
import { useRemoteOps } from "../components/remoteOps";
import { useStashShelf } from "../components/stashShelf";
import { t } from "../i18n";
import { notify, type NoteSpec } from "../notify";
import type { LogState } from "./logState";
import { msgOf, type Repository, type Say } from "./repository";
import type { Windows } from "./windows";

export type Ask = ReturnType<typeof useDialog>[1];

/** Report in a notification balloon (bottom-right); an undoable operation gets an "Undo" link, which calls `undo` */
export function useSay() {
  /** Set once the op log exists */
  const undo = useRef<(id: number) => void>(() => {});
  const say: Say = useCallback((msg, op) => {
    const spec: NoteSpec = typeof msg === "string" ? { title: msg } : msg;
    if (!spec.title) return;
    const link = op?.undoable ? [{ label: t("撤销"), run: () => undo.current(op.id) }] : [];
    notify({ ...spec, actions: [...(spec.actions ?? []), ...link] });
  }, []);
  return { say, undo };
}

export function useOperations(r: Repository, { locate, setSelected }: LogState, { ask, say, undo }: { ask: Ask } & ReturnType<typeof useSay>) {
  const { repo, refs, status, logKey, done, failed, setError } = r;
  const branches = useBranchOps({
    repo,
    refs,
    ask,
    done: useCallback(
      (st: RepoState, message: string, op?: OpInfo) => {
        done(st, message, op);
        setSelected(null);
      },
      [done, setSelected],
    ),
    failed,
    say,
  });
  const remote = useRemoteOps({ repo, done, failed, say, locate: (id) => void locate(id) });
  // Submodules: re-read with the branch list and worktree status (their state follows both); only when the repository has a .gitmodules
  const [subs, setSubs] = useState<Submodule[] | null>(null);
  useEffect(() => {
    if (!repo?.submodules) return setSubs(null);
    let live = true;
    api.submoduleList().then((l) => live && setSubs(l), () => live && setSubs(null));
    return () => {
      live = false;
    };
  }, [repo?.path, repo?.submodules, refs, status]);
  /** Bumped after downloading LFS files so open file views read their contents again */
  const [lfsVer, setLfsVer] = useState(0);
  const lfsPull = async () => {
    if (!(await api.lfsInstalled())) return setError(t("没有安装 Git LFS（git-lfs），装好后才能下载 LFS 文件"));
    if (await remote.lfsPull()) setLfsVer((v) => v + 1);
  };
  const oplog = useOplog({ refreshKey: logKey, ask, applied: done, failed });
  undo.current = (id) => oplog.undo(id);
  // Shelf and stash (spec §4.9)
  const shelves = useStashShelf({ refreshKey: logKey, ask, done, failed, say });
  // Commit operations (spec §5.6): shared by the detail icon row, context menu and F2
  const commits = useCommitOps({ ask, done, failed, say, head: repo?.head.commit });
  // Rebasing commits (spec §9)
  const rebase = useRebase({ ask, done, failed, say });
  const bisect = useBisect({ refreshKey: `${logKey}|${repo?.bisecting ? 1 : 0}|${repo?.head.commit ?? ""}`, done, failed, say });

  // Discarding changes, untracked files (spec §4.7, §4.8)
  const runWrite = async (p: Promise<{ state: RepoState; op?: OpInfo }>, message: string) => {
    try {
      const w = await p;
      done(w.state, message, w.op);
    } catch (e) {
      failed(msgOf(e));
    }
  };
  const discard = (paths: string[]) =>
    ask({
      title: paths.length === 1 ? t("丢弃 {0} 的改动", paths[0]) : t("丢弃 {0} 个文件的改动", paths.length),
      message: t("这些文件回到最近一次提交的样子，新增的文件会被删除。可以在操作时间线里撤销。"),
      confirm: t("丢弃"),
      danger: true,
      onSubmit: () => runWrite(api.changesDiscard(paths), t("已丢弃改动")),
    });
  const untracked = (kind: "add" | "ignore" | "delete", path: string) => {
    if (kind === "add") return runWrite(api.untrackedAdd(path), t("已把 {0} 加入版本控制", path));
    if (kind === "ignore") return runWrite(api.untrackedIgnore(path), t("已把 {0} 加入 .gitignore", path));
    ask({
      title: t("删除 {0}", path),
      message: t("文件会移到系统的废纸篓，需要时可以从废纸篓里找回。"),
      confirm: t("删除"),
      danger: true,
      onSubmit: () => runWrite(api.untrackedDelete(path), t("已把 {0} 移到废纸篓", path)),
    });
  };

  const deleteAllUntracked = () => {
    const n = status?.untracked.length ?? 0;
    ask({
      title: t("删除所有未跟踪的文件"),
      message: t("{0} 个未跟踪的文件会移到系统的废纸篓，被 .gitignore 忽略的文件不受影响。可以在操作时间线里撤销，也能从废纸篓里找回。", n),
      items: (status?.untracked ?? []).slice(0, 12).concat(n > 12 ? [t("… 还有 {0} 个", n - 12)] : []),
      confirm: t("移到废纸篓"),
      danger: true,
      onSubmit: () => runWrite(api.untrackedDeleteAll(), t("已把 {0} 个未跟踪的文件移到废纸篓", n)),
    });
  };

  return {
    branches, remote, subs, lfsVer, lfsPull, oplog, shelves, commits, rebase, bisect, runWrite, discard, untracked, deleteAllUntracked,
    // Undo is also blocked during a bisect (undo would move HEAD, out of sync with Git's bisect state)
    undoBlocked: repo?.state !== "normal" || !!repo?.bisecting,
  };
}
export type Operations = ReturnType<typeof useOperations>;

/** origin on GitHub / GitLab (pull / merge requests), and opening the create dialog filled in from the latest commit */
export function useHosting({ repo, refs }: Repository, w: Windows) {
  const [hosting, setHosting] = useState<Hosting | null>(null);
  const remoteCount = refs?.remotes.length ?? 0;
  const path = repo?.path;
  useEffect(() => {
    if (!path) return setHosting(null);
    let live = true;
    api.hostingInfo().then(
      (h) => live && setHosting(h),
      () => live && setHosting(null),
    );
    return () => {
      live = false;
    };
  }, [path, remoteCount]);
  const openNewPr = () => {
    const c = repo?.head.commit;
    const fill = (title = "", body = "") => w.show({ newPr: { title, body } });
    if (!c) return fill();
    api.commitDetail(c).then(
      (d) => fill(d.commit.title, d.commit.body.trim()),
      () => fill(),
    );
  };
  return { hosting, openNewPr };
}
