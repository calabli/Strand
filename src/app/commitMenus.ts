// Context menus of commits in the log, for one commit and for several, and the same actions for the commit details.

import { api, errOf, openUrl } from "../api/commands";
import type { Commit, CommitCaps, RepoState, Selection } from "../api/types";
import { branchActions } from "../components/BranchTree";
import type { useFavorites } from "../components/branchOps";
import { COMMIT_ICONS, commitActions } from "../components/commitOps";
import { shortId } from "../components/format";
import type { MenuEntry, MenuState } from "../components/Menu";
import { t } from "../i18n";
import type { BranchMenuOps } from "./branchMenus";
import type { LogState } from "./logState";
import type { Operations } from "./operations";
import { msgOf, type Repository, type Say } from "./repository";
import type { Windows } from "./windows";

interface Context {
  r: Repository;
  repo: RepoState;
  log: LogState;
  ops: Operations;
  branchOps: BranchMenuOps;
  favorites: ReturnType<typeof useFavorites>;
  w: Windows;
  say: Say;
  setMenu: (m: MenuState) => void;
  /** Files and lines checked in the commit panel (for fixup and squash) */
  panelSel: Selection;
  openPickFiles: (c: Commit, initial: string[], revert: boolean) => void;
}

export function commitMenus({ r, repo, log, ops, branchOps, favorites, w, say, setMenu, panelSel, openPickFiles }: Context) {
  const { refs, repoGen, setError } = r;
  const { branches, commits, rebase, bisect, remote } = ops;
  const { multi, multiPick } = log;
  const openPatch = (title: string, p: Promise<string>, name: string) => w.showPatch(title, p, name, (e) => setError(msgOf(e)));
  const extra = {
    checkout: (c: Commit) => branches.checkoutRev(c.id),
    newBranch: (c: Commit) => branches.create({ rev: c.id, label: shortId(c.id) }),
    newTag: (c: Commit) => branches.createTag(c.id),
    rebaseFrom: (c: Commit) => rebase.open(c.id),
    patch: (c: Commit) => openPatch(t("提交 {0} 的补丁", shortId(c.id)), api.patchCommit(c.id), `${shortId(c.id)}.patch`),
    tree: (c: Commit) => w.show({ treeOf: { id: c.id, title: t("{0} 时的仓库", shortId(c.id)) } }),
    compareLocal: (c: Commit) => {
      log.setCompareBase(c.id);
      void log.locate("HEAD");
    },
    setBase: (c: Commit) => {
      log.setCompareBase(c.id);
      say(t("已设为比较起点，在日志里选另一个提交查看差别"));
    },
    pushTo: (c: Commit) => remote.openPush(c.id),
  };
  const commitMenu = (c: Commit, caps: CommitCaps | null): MenuEntry[] =>
    commitActions(c, caps, commits, branches.current, {
      checkout: () => extra.checkout(c),
      newBranch: () => extra.newBranch(c),
      newTag: () => extra.newTag(c),
      rebaseFrom: () => extra.rebaseFrom(c),
      patch: () => extra.patch(c),
      tree: () => extra.tree(c),
      compareLocal: () => extra.compareLocal(c),
      setBase: () => extra.setBase(c),
      pushTo: () => extra.pushTo(c),
      fixup: () => rebase.fixup(c, panelSel),
      squashInto: () => rebase.squashInto(c, panelSel),
      picked: panelSel.files.length,
      // Branch submenu: local branches pointing at this commit, or the current branch if none (spec §5.6)
      branches: (() => {
        const all = refs?.branches ?? [];
        const here = all.filter((b) => b.head === c.id);
        const list = here.length ? here : all.filter((b) => b.is_current);
        return list.map((b) => ({ name: b.name, items: branchActions(b, branchOps, favorites.favs.has(b.name), favorites.toggle, repo.state !== "normal") }));
      })(),
      jump: log.jumpToCommit,
      openWeb: (url: string) => openUrl(url).catch((e) => setError(errOf(e).message)),
      bisect: repo.state === "normal" || bisect.active ? { active: bisect.active, mark: (m) => bisect.mark(m, c.id) } : undefined,
      pickFiles: repo.state === "normal" && !repo.bisecting ? (revert) => openPickFiles(c, [], revert) : undefined,
    });
  const multiMenu = (): MenuEntry[] => [
    { label: t("拣选 {0} 个提交到当前分支", multi.length), icon: COMMIT_ICONS.cherry, run: () => commits.cherryPick(multi), disabled: !multiPick?.ok, why: multiPick?.why ?? t("正在读取…") },
    "-",
    { label: t("压缩成一个提交"), icon: COMMIT_ICONS.squash, run: () => rebase.squashMany(multi) },
    { label: t("丢弃 {0} 个提交…", multi.length), icon: COMMIT_ICONS.drop, run: () => rebase.dropMany(multi), danger: true },
    "-",
    { label: t("取消多选"), icon: COMMIT_ICONS.cancel, run: () => log.setMulti([]) },
  ];
  /** Right-click on a commit in the log */
  const openMenu = (c: Commit, x: number, y: number) => {
    if (multi.length >= 2 && multi.includes(c.id)) return setMenu({ x, y, items: multiMenu() });
    log.setMulti([]);
    log.setSelected(c);
    const gen = repoGen.current;
    const show = (caps: CommitCaps | null) => gen === repoGen.current && setMenu({ x, y, items: commitMenu(c, caps) });
    api.commitCaps(c.id).then(show, () => show(null));
  };
  return { extra, openMenu };
}
export type CommitMenus = ReturnType<typeof commitMenus>;
