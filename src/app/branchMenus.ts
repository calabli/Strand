// What the menus of branches, tags, submodules and worktrees can do (the branch tree, the branch pop-up, the commit menu).

import { api, errOf, revealPath } from "../api/commands";
import type { Branch, Worktree } from "../api/types";
import { defaultCleanTarget } from "../components/CleanBranches";
import { t, tr } from "../i18n";
import type { LogState } from "./logState";
import type { Ask, Operations } from "./operations";
import type { Repository } from "./repository";
import type { Windows } from "./windows";

/** A submodule's folder: the repository root plus its path, with the root's separator (Windows paths use \\) */
const joinPath = (root: string, rel: string) => {
  const sep = root.includes("\\") && !root.includes("/") ? "\\" : "/";
  return root.replace(/[\\/]+$/, "") + sep + rel.split("/").join(sep);
};

export function branchMenuOps({ r, log, ops, w, ask }: { r: Repository; log: LogState; ops: Operations; w: Windows; ask: Ask }) {
  const { repo, open, done, setError } = r;
  const { remote } = ops;
  return {
    ...ops.branches,
    compareWith: (name: string) => {
      const head = repo?.head.commit;
      if (!head) return;
      log.setCompareBase(head);
      void log.locate(`refs/heads/${name}`);
    },
    cleanMerged: (into?: string) => {
      const target = into ?? defaultCleanTarget(r.refs?.branches ?? []);
      if (target) w.show({ cleanInto: target });
    },
    remote: {
      deleteBranch: (name: string) =>
        ask({
          title: t("删除远程分支 {0}", name),
          message: t("远程上的这个分支会被删除，其他人抓取后也就没有了。本地分支不受影响。这一步不能撤销。"),
          confirm: t("删除"),
          danger: true,
          onSubmit: () => void remote.deleteRemoteBranch(name),
        }),
      deleteTag: (name: string) =>
        ask({
          title: t("删除远程标签 {0}", name),
          message: t("只删除远程上的标签，本地的标签保留，之后还能重新推送。这一步不能撤销。"),
          confirm: t("删除"),
          danger: true,
          onSubmit: () => void remote.deleteRemoteTag(name),
        }),
      setUpstream: (b: Branch) => w.show({ upstream: b }),
      busy: !!remote.running,
    },
    submodule: {
      update: (paths: string[]) => void remote.submoduleUpdate(paths),
      open: (path: string) => repo && void open(joinPath(repo.path, path)),
      reveal: (path: string) => repo && revealPath(joinPath(repo.path, path)).catch((e) => setError(errOf(e).message)),
      busy: !!remote.running,
    },
    // Worktrees (spec §6.6)
    worktree: {
      add: (branch?: string) => w.show({ worktree: { branch } }),
      open: (path: string) => void open(path),
      reveal: (path: string) => revealPath(path).catch((e) => setError(errOf(e).message)),
      remove: (w: Worktree) => {
        const name = w.path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? w.path;
        const removeIt = async (force: boolean): Promise<string | void> => {
          try {
            const r = await api.worktreeRemove(w.path, force);
            done(r.state, w.prunable ? t("已清理工作目录 {0} 的记录", name) : t("已移除工作目录 {0}", name), r.op);
          } catch (e) {
            const err = errOf(e);
            if (err.code !== "WORKTREE_CONFLICT" || force) return err.message;
            // There are changes: ask again after this dialog closes
            window.setTimeout(() =>
              ask({
                title: t("移除工作目录 {0}", name),
                message: t("{0}。仍然移除吗？", tr(err.message)),
                confirm: t("仍然移除"),
                danger: true,
                onSubmit: () => removeIt(true),
              }),
            );
          }
        };
        if (w.prunable) return void removeIt(false);
        ask({
          title: t("移除工作目录 {0}", name),
          message: w.branch ? t("删除文件夹 {0}。分支 {1} 和它的提交都保留。", w.path, w.branch) : t("删除文件夹 {0}。", w.path),
          confirm: t("移除"),
          danger: true,
          onSubmit: () => removeIt(false),
        });
      },
    },
  };
}
export type BranchMenuOps = ReturnType<typeof branchMenuOps>;
