// Context menus of files: in a commit's details, the project tree, the commit panel and the file tabs, with what their
// entries do (take a version back, compare two files or with the clipboard, track or ignore).

import { api, ApiError, errOf } from "../api/commands";
import type { Commit, FileChange, OpInfo, RepoState, WorktreeStatus } from "../api/types";
import { COMMIT_ICONS } from "../components/commitOps";
import type { useDialog } from "../components/Dialog";
import { shortId } from "../components/format";
import { isImage } from "../components/ImageDiff";
import type { MenuEntry, MenuState } from "../components/Menu";
import type { DiffTarget, TextSide } from "./diffTarget";
import type { useFileTabs } from "./fileTabs";
import { t } from "../i18n";

const msgOf = (e: unknown) => (e instanceof ApiError ? e.message : String(e));

interface Context {
  repo: RepoState;
  status: WorktreeStatus | null;
  ask: ReturnType<typeof useDialog>[1];
  say: (message: string) => void;
  setMenu: (m: MenuState) => void;
  setError: (message: string) => void;
  /** An operation failed: report it and read the repository again */
  failed: (message: string) => void;
  runWrite: (p: Promise<{ state: RepoState; op?: OpInfo }>, message: string) => Promise<void>;
  openDiff: (d: DiffTarget) => void;
  openFile: ReturnType<typeof useFileTabs>["openFile"];
  setPickFiles: (p: { commit: Commit; files: FileChange[]; initial: string[]; revert: boolean }) => void;
  /** The file chosen as the left side of a comparison */
  cmpLeft: string | null;
  setCmpLeft: (path: string | null) => void;
  onUntracked: (kind: "add" | "ignore" | "delete", path: string) => void;
  discard: (paths: string[]) => void;
  /** Changed paths under each folder (with a trailing /) */
  directoryChanges: Map<string, string[]>;
  /** The change lists these files can move to */
  moveItems: (paths: string[]) => MenuEntry[] | undefined;
  /** Show the log limited to a path */
  showHistory: (path: string) => void;
  blame: (path: string) => void;
}

export function fileMenus(c: Context) {
  const { repo, status, ask, say, setMenu, setError, failed, runWrite, openDiff, openFile, setPickFiles, cmpLeft, setCmpLeft } = c;
  const { onUntracked, discard, directoryChanges, moveItems, showHistory, blame } = c;
  const normal = repo.state === "normal";
  const busyWhy = t("合并或变基还没完成");

  // Cherry-pick or revert only some files, get a file from a revision (like the file context menu in JetBrains commit details)
  const openPickFiles = (c: Commit, initial: string[], revert: boolean, files?: FileChange[]) => {
    if (files) return setPickFiles({ commit: c, files, initial, revert });
    api.commitDetail(c.id).then(
      (d) => setPickFiles({ commit: c, files: d.files, initial, revert }),
      (e) => failed(msgOf(e)),
    );
  };
  const restoreFile = (c: Commit, f: FileChange) => {
    const del = f.status === "D";
    const local = status?.changes.some((x) => x.path === f.path) || status?.untracked.includes(f.path);
    ask({
      title: del ? t("删除工作区里的 {0}", f.path) : t("把 {0} 取回到这个版本", f.path),
      message: del
        ? t("这个提交删掉了这个文件，取回这个版本就是把工作区里的它删掉。可以在操作时间线里撤销。")
        : local
          ? t("工作区里这个文件的改动会被 {0} 的内容替换。可以在操作时间线里撤销。", shortId(c.id))
          : t("工作区里的文件换成 {0} 的内容，成为一处改动，检查后再提交。可以在操作时间线里撤销。", shortId(c.id)),
      confirm: del ? t("删除") : t("取回"),
      danger: del || !!local,
      onSubmit: () => runWrite(api.fileRestore(c.id, f.path), del ? t("已删除 {0}", f.path) : t("已把 {0} 取回到 {1}", f.path, shortId(c.id))),
    });
  };
  /** Reveal in the file manager / open with the default application (spec §12.2); gone: not in the worktree */
  const osItems = (path: string, gone = false): MenuEntry[] => [
    {
      label: t("在文件管理器中显示"),
      icon: COMMIT_ICONS.folder,
      disabled: gone,
      why: t("工作区里没有这个文件"),
      run: () => void api.fileReveal(path).catch((e) => setError(errOf(e).message)),
    },
    {
      label: t("用默认程序打开"),
      icon: COMMIT_ICONS.repo,
      disabled: gone,
      why: t("工作区里没有这个文件"),
      run: () =>
        void api.fileOpen(path).then(
          (opened) => opened || say(t("{0} 是程序或脚本，没有直接打开，已在文件管理器中显示", path)),
          (e) => setError(errOf(e).message),
        ),
    },
  ];
  const commitFileMenu = (c: Commit, f: FileChange, files: FileChange[], x: number, y: number) => {
    const ok = normal && !repo.bisecting;
    const why = t("合并或变基还没完成");
    setMenu({
      x,
      y,
      items: [
        { label: t("查看差异"), icon: COMMIT_ICONS.compare, run: () => openDiff({ kind: "commit", id: c.id, path: f.path }) },
        { label: t("查看这个文件的历史"), icon: COMMIT_ICONS.history, run: () => openFile(f.path, undefined, true) },
        "-",
        { label: t("把这个文件的改动拣选到工作区"), icon: COMMIT_ICONS.cherry, disabled: !ok, why, run: () => openPickFiles(c, [f.path], false, files) },
        { label: t("在工作区还原这个文件的改动"), icon: COMMIT_ICONS.revert, disabled: !ok, why, run: () => openPickFiles(c, [f.path], true, files) },
        { label: f.status === "D" ? t("取回这个版本（删除工作区里的文件）…") : t("取回这个版本的文件…"), icon: COMMIT_ICONS.checkout, disabled: !ok, why, run: () => restoreFile(c, f) },
        "-",
        ...osItems(f.path),
      ],
    });
  };

  // Compare any two files, compare with clipboard (like JetBrains' Compare Files / Compare with Clipboard): reads worktree content
  const readSide = async (path: string): Promise<TextSide> => {
    const f = await api.fileText(path, null);
    if (f.missing) throw new Error(t("工作区里没有 {0}", path));
    if (f.truncated) throw new Error(t("{0} 太大，不能比较", path));
    return { label: path, text: f.binary ? null : f.text ?? "", file: path };
  };
  const compareFiles = async (a: string, b: string) => {
    try {
      const [l, r] = await Promise.all([readSide(a), readSide(b)]);
      if ((l.text === null) !== (r.text === null)) return failed(t("一个是文本文件、一个是二进制文件，不能比较"));
      if (l.text === null && !(isImage(a) && isImage(b))) return failed(t("两个都是二进制文件，只有图片能比较"));
      setCmpLeft(null);
      openDiff({ kind: "texts", path: b, left: l, right: r });
    } catch (e) {
      failed(e instanceof Error ? e.message : msgOf(e));
    }
  };
  const compareClipboard = async (path: string) => {
    let clip = "";
    try {
      // In the desktop app the web clipboard API needs another "Paste" click or is refused outright, so the shell reads it
      clip = await api.clipboardText();
    } catch {
      return failed(t("读不到剪贴板"));
    }
    if (!clip) return say(t("剪贴板里没有文字"));
    try {
      const l = await readSide(path);
      if (l.text === null) return failed(t("二进制文件不能和剪贴板比较"));
      openDiff({ kind: "texts", path, left: l, right: { label: t("剪贴板"), text: clip } });
    } catch (e) {
      failed(e instanceof Error ? e.message : msgOf(e));
    }
  };
  const compareItems = (path: string): MenuEntry[] => [
    ...(cmpLeft && cmpLeft !== path ? [{ label: t("和 {0} 比较", cmpLeft), icon: COMMIT_ICONS.compare, run: () => compareFiles(cmpLeft, path) }] : []),
    {
      label: cmpLeft === path ? t("已选为比较的左边") : t("选为比较的左边"),
      icon: COMMIT_ICONS.base,
      checked: cmpLeft === path,
      run: () => {
        setCmpLeft(path);
        say(t("已选 {0}。再在另一个文件上右键，选“和 {0} 比较”", path));
      },
    },
    { label: t("和剪贴板比较"), icon: COMMIT_ICONS.copy, run: () => compareClipboard(path) },
  ];
  const gitTrackingItems = (path: string): MenuEntry[] => {
    const directory = path.endsWith("/");
    const hasUntracked = status?.untracked.some((file) => directory ? file.startsWith(path) : file === path) ?? false;
    return [
      { label: t("加入 Git 跟踪"), icon: COMMIT_ICONS.commit, disabled: !hasUntracked,
        why: !status ? t("正在读取工作区…") : directory ? t("目录里没有未跟踪文件") : t("Git 已跟踪"), run: () => onUntracked("add", path) },
      { label: t("加入 Git 忽略规则"), icon: COMMIT_ICONS.cancel, disabled: !directory && !hasUntracked,
        why: !status ? t("正在读取工作区…") : t("Git 忽略规则作用于未跟踪文件"), run: () => onUntracked("ignore", path) },
    ];
  };
  const projectFileMenu = (path: string, x: number, y: number) =>
    setMenu({
      x,
      y,
      items: [
        { label: t("打开"), icon: COMMIT_ICONS.tree, run: () => openFile(path) },
        { label: t("查看这个文件的历史"), icon: COMMIT_ICONS.history, run: () => openFile(path, undefined, true) },
        "-",
        ...gitTrackingItems(path),
        "-",
        ...compareItems(path),
        "-",
        ...osItems(path),
      ],
    });

  const projectDirectoryMenu = (directory: string, x: number, y: number) => {
    const paths = directoryChanges.get(directory);
    const tracked = status?.changes.map((c) => c.path).filter((p) => p.startsWith(directory)) ?? [];
    const targets = tracked.length ? moveItems(tracked) : undefined;
    setMenu({
      x,
      y,
      items: [
        ...gitTrackingItems(directory),
        ...(paths?.length ? [
          "-" as const,
          { label: t("查看目录改动"), icon: COMMIT_ICONS.compare, run: () => openDiff({ kind: "worktree", directory, path: paths[0] }) },
          { label: t("移到变更列表"), sub: targets, disabled: !targets, why: tracked.length ? t("正在读取工作区…") : t("这个目录只有未跟踪的文件") },
        ] : []),
      ],
    });
  };

  // Context menu for files in the commit panel (spec §12.2)
  const fileMenu = (path: string, x: number, y: number) =>
    setMenu({
      x,
      y,
      items: status?.untracked.includes(path)
        ? [
            { label: t("查看内容"), icon: COMMIT_ICONS.compare, run: () => openDiff({ kind: "worktree", path }) },
            "-",
            ...compareItems(path),
            "-",
            ...osItems(path),
            "-",
            ...gitTrackingItems(path),
            { label: t("删除（移到废纸篓）…"), icon: COMMIT_ICONS.drop, danger: true, run: () => onUntracked("delete", path) },
          ]
        : [
        { label: t("查看差异"), icon: COMMIT_ICONS.compare, run: () => openDiff({ kind: "worktree", path }) },
        { label: t("查看这个文件的历史"), icon: COMMIT_ICONS.history, run: () => showHistory(path) },
        { label: t("逐行追溯"), icon: COMMIT_ICONS.patch, run: () => blame(path), disabled: status?.changes.find((c) => c.path === path)?.status === "D", why: t("文件已经删除") },
        "-",
        ...(status?.changes.find((c) => c.path === path)?.status === "D" ? [] : [...compareItems(path), "-" as const, ...osItems(path), "-" as const]),
        { label: t("丢弃改动…"), icon: COMMIT_ICONS.drop, run: () => discard([path]), danger: true, disabled: !normal, why: busyWhy },
      ],
    });

  return { openPickFiles, osItems, gitTrackingItems, commitFileMenu, projectFileMenu, projectDirectoryMenu, fileMenu };
}
