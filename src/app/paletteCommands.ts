// Command palette commands (spec §12.1), calling the same operations as icon buttons and context menus.

import { api, errOf, pickFolder } from "../api/commands";
import type { Hosting, RepoState } from "../api/types";
import { SHORTCUTS, type PaletteCommand } from "../components/CommandPalette";
import { COMMIT_ICONS } from "../components/commitOps";
import { keys } from "../components/format";
import { prGoLabel, prNewLabel } from "../components/PullRequests";
import type { useQuickOpen } from "../components/QuickOpen";
import type { useUpdates } from "../components/updates";
import { setLang, t } from "../i18n";
import { ACTIONS, hintOf } from "../keymap";
import { goBack, goForward } from "../nav";
import { setZoom, stepZoom, zoomLabel, zoomLevel, ZOOMS } from "../zoom";
import type { BranchMenuOps } from "./branchMenus";
import type { ConflictSession } from "./conflictSession";
import type { FileTabs } from "./fileTabs";
import type { LogState } from "./logState";
import type { Ask, Operations } from "./operations";
import type { Repository } from "./repository";
import type { Windows } from "./windows";

interface Context {
  r: Repository;
  repo: RepoState;
  log: LogState;
  ops: Operations;
  branchOps: BranchMenuOps;
  conflict: ConflictSession;
  fileTabs: FileTabs;
  quick: ReturnType<typeof useQuickOpen>;
  w: Windows;
  ask: Ask;
  updates: ReturnType<typeof useUpdates>;
  hosting: Hosting | null;
  openNewPr: () => void;
  setTab: (tab: "log" | "console" | "terminal" | "prs") => void;
  /** The branch tree in the log */
  tree: { open: boolean; toggle: () => void };
  /** The panel on the left and its tabs */
  panel: { open: boolean; toggle: () => void; setTab: (tab: "commit" | "shelf" | "stash" | "files") => void };
  jumpTo: () => void;
  openTerminal: () => void;
}

export function paletteCommands(c: Context): PaletteCommand[] {
  const { r, repo, log, ops, branchOps, conflict, fileTabs, quick, w, ask, hosting, setTab, tree, panel } = c;
  const { refs, status, setError } = r;
  const { branches, remote, oplog, shelves, rebase, lfsPull, undoBlocked } = ops;
  const cur = refs?.branches.find((x) => x.is_current);
  const normal = repo.state === "normal";
  const busyWhy = t("合并或变基还没完成");
  const v = t("视图");
  const o = t("操作");
  const b = t("分支");
  const list: PaletteCommand[] = [
    { id: "go-log", section: v, icon: COMMIT_ICONS.history, label: t("转到历史"), run: () => setTab("log") },
    { id: "go-console", section: v, icon: COMMIT_ICONS.console, label: t("转到控制台"), run: () => setTab("console") },
    { id: "go-terminal", section: v, icon: COMMIT_ICONS.console, label: t("转到终端"), hint: hintOf("terminal"), run: () => setTab("terminal") },
    ...(hosting
      ? [
          { id: "go-prs", section: v, icon: COMMIT_ICONS.merge, label: prGoLabel(hosting), run: () => setTab("prs") },
          { id: "new-pr", section: b, icon: COMMIT_ICONS.merge, label: prNewLabel(hosting), run: c.openNewPr },
        ]
      : []),
    { id: "go-changes", section: v, icon: COMMIT_ICONS.changes, label: t("转到改动"), run: () => panel.setTab("commit") },
    { id: "fetch", section: o, icon: COMMIT_ICONS.fetch, label: t("抓取"), run: () => remote.fetch() },
    ...(repo.submodules
      ? [{ id: "submodules", section: o, icon: COMMIT_ICONS.pull, label: t("更新全部子模块"), disabled: !!remote.running, why: t("网络操作进行中"), run: () => void remote.submoduleUpdate([]) }]
      : []),
    ...(repo.lfs ? [{ id: "lfs-pull", section: o, icon: COMMIT_ICONS.fetch, label: t("下载 LFS 文件"), disabled: !!remote.running, why: t("网络操作进行中"), run: () => void lfsPull() }] : []),
    { id: "pull", section: o, icon: COMMIT_ICONS.pull, label: t("拉取"), run: () => remote.pull(), disabled: !normal || !cur?.upstream, why: !normal ? busyWhy : t("这个分支没有跟踪的远程分支") },
    { id: "push", section: o, icon: COMMIT_ICONS.push, label: t("推送"), run: () => remote.openPush(), disabled: repo.head.kind !== "branch", why: t("现在不在任何分支上") },
    { id: "undo", section: o, icon: COMMIT_ICONS.undo, label: t("撤销上一步"), hint: hintOf("undo"), run: () => oplog.undo(), disabled: !oplog.list.can_undo || undoBlocked, why: undoBlocked ? busyWhy : t("没有可以撤销的操作") },
    { id: "redo", section: o, icon: COMMIT_ICONS.redo, label: t("重做"), hint: hintOf("redo"), run: oplog.redo, disabled: !oplog.list.can_redo || undoBlocked, why: undoBlocked ? busyWhy : t("没有可以重做的操作") },
    { id: "apply-patch", section: o, icon: COMMIT_ICONS.applyPatch, label: t("应用补丁…"), run: () => w.show({ applying: { text: "" } }), disabled: !normal, why: busyWhy },
    { id: "new-branch", section: b, icon: COMMIT_ICONS.branch, label: t("新建分支…"), run: () => branches.create() },
    { id: "clean-branches", section: b, icon: COMMIT_ICONS.drop, label: t("清理已合并的分支…"), run: () => branchOps.cleanMerged() },
    { id: "checkout-rev", section: b, icon: COMMIT_ICONS.checkout, label: t("检出标签或指定版本…"), run: () => branches.checkoutRev(), disabled: !normal, why: busyWhy },
    ...(refs?.branches ?? [])
      .filter((x) => !x.is_current)
      .map((x) => ({ id: "switch-" + x.name, section: b, icon: COMMIT_ICONS.switch, label: t("切换到 {0}", x.name), run: () => branches.switchTo(x.name), disabled: !normal, why: busyWhy })),
    { id: "rebase", section: t("变基"), icon: COMMIT_ICONS.rebase, label: t("整理当前分支的提交…"), run: () => rebase.open(), disabled: !normal, why: busyWhy },
  ];
  if (conflict.session) {
    const x = t("冲突");
    list.push(
      { id: "conflicts", section: x, icon: COMMIT_ICONS.conflict, label: t("继续解决冲突"), run: () => conflict.resume() },
      {
        id: "conflict-list",
        section: x,
        icon: COMMIT_ICONS.changes,
        label: t("打开冲突列表"),
        run: () => conflict.resume("list"),
      },
      {
        id: "conflict-auto",
        section: x,
        icon: COMMIT_ICONS.merge,
        label: t("接受所有没有冲突的修改块"),
        run: () => conflict.resume("auto"),
      },
      { id: "abort", section: x, icon: COMMIT_ICONS.cancel, label: t("中止合并…"), run: branches.abortMerge },
    );
  }
  const m = t("其他");
  list.push(
    { id: "remotes", section: o, icon: COMMIT_ICONS.fetch, label: t("管理远程…"), run: () => w.show({ remotes: true }) },
    { id: "reflog", section: m, icon: COMMIT_ICONS.history, label: t("查看操作记录（reflog）…"), run: () => w.show({ reflog: true }) },
    { id: "jump", section: m, icon: COMMIT_ICONS.jump, label: t("跳到提交…"), run: c.jumpTo },
    { id: "search", section: m, icon: COMMIT_ICONS.search, label: t("搜索日志"), hint: hintOf("searchLog"), run: () => {
      setTab("log");
      log.searchLog();
    } },
    { id: "tree", section: m, icon: COMMIT_ICONS.sidebar, label: tree.open ? t("隐藏分支树") : t("显示分支树"), run: tree.toggle },
    { id: "panel", section: m, icon: COMMIT_ICONS.sidebar, label: panel.open ? t("隐藏提交面板") : t("显示提交面板"), run: panel.toggle },
    { id: "shelf", section: m, icon: COMMIT_ICONS.shelf, label: t("打开暂存架"), run: () => panel.setTab("shelf") },
    { id: "stash", section: m, icon: COMMIT_ICONS.stash, label: t("打开贮藏"), run: () => panel.setTab("stash") },
    { id: "files", section: m, icon: COMMIT_ICONS.tree, label: t("项目文件（目录树和文件修改链）"), run: () => {
      panel.setTab("files");
      if (!panel.open) panel.toggle();
    } },
    { id: "stash-push", section: m, icon: COMMIT_ICONS.stash, label: t("贮藏全部改动"), run: () => shelves.stash(status?.untracked ?? []), disabled: !normal, why: busyWhy },
    { id: "reload", section: m, icon: COMMIT_ICONS.reload, label: t("重新读取仓库"), run: r.reload },
    { id: "repos", section: m, icon: COMMIT_ICONS.repo, label: t("切换仓库…"), run: () => w.show({ repos: { x: 12, y: 48 } }) },
    { id: "open", section: m, icon: COMMIT_ICONS.folder, label: t("打开仓库…"), run: r.choose },
    { id: "clone", section: m, icon: COMMIT_ICONS.clone, label: t("克隆仓库…"), run: () => w.show({ clone: true }) },
    { id: "worktree-add", section: m, icon: COMMIT_ICONS.folder, label: t("新建工作目录…"), run: () => w.show({ worktree: {} }) },
    {
      id: "new-window",
      section: m,
      icon: COMMIT_ICONS.repo,
      label: t("在新窗口中打开仓库…"),
      run: () => void pickFolder(t("在新窗口中打开仓库")).then((p) => (p ? api.openNewWindow(p) : undefined)).catch((e) => setError(errOf(e).message)),
    },
    { id: "terminal", section: m, icon: COMMIT_ICONS.console, label: t("在终端中打开"), run: c.openTerminal },
    { id: "go-file", section: v, icon: COMMIT_ICONS.search, label: t("按名字打开文件…"), hint: hintOf("goFile"), run: () => quick.openByName() },
    { id: "nav-back", section: v, icon: COMMIT_ICONS.undo, label: t("后退到跳转之前的位置"), hint: hintOf("navBack"), run: goBack },
    { id: "nav-forward", section: v, icon: COMMIT_ICONS.redo, label: t("前进"), hint: hintOf("navForward"), run: goForward },
    { id: "notes", section: v, icon: COMMIT_ICONS.history, label: t("通知记录…"), run: () => w.show({ history: true }) },
    { id: "stats", section: m, icon: COMMIT_ICONS.history, label: t("贡献统计…"), run: () => w.show({ stats: "contrib" }) },
    { id: "code-lines", section: m, icon: COMMIT_ICONS.history, label: t("代码行数：按语言统计代码、注释和空行…"), run: () => w.show({ stats: "lines" }) },
    { id: "complexity", section: m, icon: COMMIT_ICONS.history, label: t("函数复杂度：圈复杂度、超大函数和参数个数…"), run: () => w.show({ stats: "complexity" }) },
    { id: "sparse", section: m, icon: COMMIT_ICONS.folder, label: t("稀疏检出：只检出需要的目录…"), run: () => w.show({ sparse: true }) },
    { id: "preview-plugins", section: v, icon: COMMIT_ICONS.gear, label: t("预览插件…"), run: () => w.show({ plugins: true }) },
    { id: "hooks", section: m, icon: COMMIT_ICONS.gear, label: t("Git 钩子（pre-commit 等）…"), run: () => w.show({ hooks: true }) },
    { id: "maintenance", section: m, icon: COMMIT_ICONS.gear, label: t("仓库维护（清理、冲突记忆）…"), run: () => w.show({ maintenance: true }) },
    { id: "recent-files", section: m, icon: COMMIT_ICONS.history, label: t("最近的文件…"), hint: hintOf("recentFiles"), run: () => quick.openRecent() },
    { id: "reopen-file", section: m, icon: COMMIT_ICONS.history, label: t("重新打开关掉的标签页"), hint: hintOf("reopenTab"), disabled: !fileTabs.closedRef.current.length, why: t("还没有关过标签页"), run: fileTabs.reopen },
    { id: "settings", section: m, icon: COMMIT_ICONS.gear, label: t("设置…"), hint: hintOf("settings"), run: () => w.show({ settings: {} }) },
    { id: "zoom-in", section: v, icon: COMMIT_ICONS.search, label: t("放大"), hint: hintOf("zoomIn"), disabled: zoomLevel() >= ZOOMS[ZOOMS.length - 1], why: t("已经是最大（{0}）", zoomLabel()), run: () => stepZoom(1) },
    { id: "zoom-out", section: v, icon: COMMIT_ICONS.search, label: t("缩小"), hint: hintOf("zoomOut"), disabled: zoomLevel() <= ZOOMS[0], why: t("已经是最小（{0}）", zoomLabel()), run: () => stepZoom(-1) },
    { id: "zoom-reset", section: v, icon: COMMIT_ICONS.search, label: t("实际大小（100%）"), hint: hintOf("zoomReset"), disabled: zoomLevel() === 1, why: t("现在就是 100%"), run: () => setZoom(1) },
    { id: "update-check", section: m, icon: COMMIT_ICONS.gear, label: t("检查更新…"), run: () => c.updates.check(true) },
    { id: "git-config", section: m, icon: COMMIT_ICONS.gear, label: t("Git 配置（用户名、邮箱、代理）…"), run: () => w.show({ settings: { section: "git" } }) },
    { id: "lang-zh", section: m, icon: COMMIT_ICONS.web, label: "中文", run: () => setLang("zh") },
    { id: "lang-en", section: m, icon: COMMIT_ICONS.web, label: "English", run: () => setLang("en") },
    { id: "keys", section: m, icon: COMMIT_ICONS.keys, label: t("查看快捷键"), run: () =>
      ask({ title: t("快捷键"), items: [...ACTIONS.map((x) => `${hintOf(x.id)}　${t(x.label)}`), ...SHORTCUTS.filter(([k]) => !/^(⌘K|⌘F|⌘D|⌘↵|⌥⌘↵|⌘Z \/ ⇧⌘Z)$/.test(k)).map(([k, d]) => `${keys(k)}　${t(d)}`)], message: t("可以在设置的“快捷键”里修改"), confirm: t("关闭"), onSubmit: () => {} }) },
  );
  return list;
}
