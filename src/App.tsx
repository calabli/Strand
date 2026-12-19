// The main window: puts together the open repository's state (src/app) and the parts that show it (src/components).

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errOf } from "./api/commands";
import type { CommitCreated, Selection } from "./api/types";
import { branchMenuOps } from "./app/branchMenus";
import { commitMenus } from "./app/commitMenus";
import { useConflictSession } from "./app/conflictSession";
import { useDiffTabs } from "./app/diffTabs";
import { useDroppedPatch } from "./app/droppedPatch";
import { fileMenus } from "./app/fileMenus";
import { useFileTabs } from "./app/fileTabs";
import { useLeaveGuard } from "./app/leaveGuard";
import { useLineRollback, useLineSelection } from "./app/lines";
import { useLogState } from "./app/logState";
import { useHosting, useOperations, useSay } from "./app/operations";
import { paletteCommands } from "./app/paletteCommands";
import { useRepository, useRepoWatch } from "./app/repository";
import { useAppKeys, useLogKeys, useTabKeys, useUndoKeys } from "./app/shortcuts";
import { useStoredToggle } from "./app/storedToggle";
import { useWindows } from "./app/windows";
import { AppWindows, CloneWindow } from "./components/AppWindows";
import { Balloons } from "./components/Balloons";
import { useFavorites } from "./components/branchOps";
import type { CommitPanelActions } from "./components/CommitPanel";
import { CompareView } from "./components/compareTools";
import { ConflictView } from "./components/ConflictView";
import { ConsoleView } from "./components/ConsoleView";
import { Detail } from "./components/Detail";
import { useDialog } from "./components/Dialog";
import { DiffPane } from "./components/DiffPane";
import { EditorTabs } from "./components/EditorTabs";
import { FileView } from "./components/FileView";
import { findRegExp, shortId } from "./components/format";
import { LogPane } from "./components/LogPane";
import { Menu, type MenuState } from "./components/Menu";
import { PullRequestsView, prWord } from "./components/PullRequests";
import { QuickOpen, useQuickOpen } from "./components/QuickOpen";
import { prefetchSettings } from "./components/RepoAndSettings";
import { SidePanel, type PanelTab } from "./components/SidePanel";
import { paneVars, Splitter } from "./components/Splitter";
import { StartScreen } from "./components/StartScreen";
import { TerminalView, type TerminalHandle } from "./components/TerminalView";
import { Toolbar } from "./components/Toolbar";
import { UpdateCard, useUpdates } from "./components/updates";
import { isDirty } from "./editState";
import { t, tr } from "./i18n";
import { useKeymap } from "./keymap";
import { clearNav } from "./nav";
import { settings } from "./settings";
import { clearSymbolCache } from "./symbols";

type Tab = "log" | "console" | "terminal" | "diff" | "file" | "prs";

export default function App() {
  // Re-render when shortcuts are changed in settings (hints in menus and the palette)
  useKeymap();
  const [dialog, ask, cancelDialog] = useDialog();
  const saying = useSay();
  const { say } = saying;
  const { confirmDiscard, confirmEnd, confirmLeave, confirmUpdate } = useLeaveGuard(ask);
  const w = useWindows();
  const [menu, setMenu] = useState<MenuState | null>(null);

  // ---------- What the middle shows
  const [tab, setTab] = useState<Tab>("log");
  const showLog = () => setTab("log");
  /** The terminal panel stays mounted (shells keep running) once it has been shown */
  const [termUsed, setTermUsed] = useState(false);
  useEffect(() => {
    if (tab === "terminal") setTermUsed(true);
  }, [tab]);
  const termRef = useRef<TerminalHandle>(null);
  /** The tab to go back to when the terminal shortcut closes the terminal */
  const lastTabRef = useRef<Tab>("log");
  if (tab !== "terminal") lastTabRef.current = tab;
  const fileTabs = useFileTabs<Tab>(setTab);
  const { files, fileOpen, openFile, closeFiles } = fileTabs;
  /** Close file tabs, asking first when one has unsaved edits */
  const closeFilesSafe = useCallback(
    (paths: string[]) => void confirmDiscard(paths.filter(isDirty)).then((ok) => ok && closeFiles(paths)),
    [confirmDiscard, closeFiles],
  );

  // ---------- The repository
  const onOpened = () => {
    log.reset();
    diffs.reset();
    fileTabs.reset();
    clearSymbolCache();
    clearNav();
    cancelDialog();
    w.closeRepoWindows();
    setCmpLeft(null);
    setMenu(null);
    showLog();
  };
  const r = useRepository({ say, confirmLeave, onOpened, showConsole: () => setTab("console") });
  const { git, repo, refs, status, worktreeRead, refreshStatus, setError, done } = r;
  const log = useLogState({ logKey: r.logKey, repoState: repo?.state, onShowLog: showLog });
  const { locate, selected, multi, compareBase, ui } = log;
  const diffs = useDiffTabs<Tab>(r, setTab);
  const { target, openDiff } = diffs;
  const favorites = useFavorites(repo?.path ?? null, refs, r.refreshRefs);
  const ops = useOperations(r, log, { ask, ...saying });
  const { remote, oplog, commits, rebase, undoBlocked } = ops;
  const conflict = useConflictSession(r);
  const { hosting, openNewPr } = useHosting(r, w);
  const [prKey, setPrKey] = useState(0);
  useEffect(() => {
    if (!hosting && tab === "prs") setTab("log");
  }, [hosting, tab]);
  useRepoWatch(r, { oplog: oplog.refresh, shelves: ops.shelves.refresh, worktree: diffs.reloadWorktree });

  // ---------- The panel on the left
  const [panelOpen, togglePanel] = useStoredToggle("strand.panelOpen");
  const [treeOpen, toggleTree] = useStoredToggle("strand.treeOpen");
  const [panel, setPanel] = useState<PanelTab>("commit");
  const commitPanel = useRef<CommitPanelActions>(null);
  const [panelSel, setPanelSel] = useState<Selection>({ files: [] });
  /** Bumped when settings close, so the commit panel re-reads the commit identity */
  const [configKey, setConfigKey] = useState(0);
  /** Compare any two files: the left side chosen first */
  const [cmpLeft, setCmpLeft] = useState<string | null>(null);
  const lines = useLineSelection(status);
  const reviewing = tab === "file" ? fileOpen : tab === "diff" && target?.kind === "worktree" ? target.path : null;
  const rollbackPath = !undoBlocked && reviewing && status?.changes.some((f) => f.path === reviewing && f.status === "M" && !f.old_path) ? reviewing : null;
  const rollback = useLineRollback(r, rollbackPath, {
    clearLines: lines.clearLines,
    say,
    onChanged: (path) => {
      oplog.refresh();
      diffs.reloadWorktree(path);
    },
  });

  // ---------- The window
  // Read the settings window's Git settings ahead, so it opens complete without the page jumping
  // eslint-disable-next-line react-hooks/exhaustive-deps -- once per repository
  useEffect(() => prefetchSettings(!!repo), [repo?.path]);
  // Window title: repository and branch (shown in the Dock / taskbar and window lists)
  const titleText = repo ? `${repo.name} — ${repo.head.kind === "branch" && repo.head.branch ? repo.head.branch : repo.head.commit ? shortId(repo.head.commit) : ""}` : "Strand";
  useEffect(() => {
    document.title = titleText;
    void api.windowSetTitle(titleText).catch(() => {});
  }, [titleText]);
  useDroppedPatch(repo?.state === "normal", (applying) => w.show({ applying }), setError);
  // App updates: checked on startup when enabled; the card shows the new version and download progress
  const updates = useUpdates({ say, confirmRestart: confirmUpdate });

  // ---------- Keys
  const quick = useQuickOpen(!!repo, fileTabs, { say, setError });
  useAppKeys(!!repo, {
    settings: () => w.show({ settings: {} }),
    palette: w.togglePalette,
    terminal: () => setTab((v) => (v === "terminal" ? lastTabRef.current : "terminal")),
  });
  useTabKeys(!!repo, {
    closeTab: () => {
      if (tab === "file" && fileOpen) closeFilesSafe([fileOpen]);
      else if (tab === "terminal") termRef.current?.closeActive();
      else if (tab === "diff") target && diffs.closeDiffs([target]);
      else return false;
      return true;
    },
    reopen: fileTabs.reopen,
  });
  useLogKeys(!!repo && tab === "log" && !conflict.active, log, ops, (c) => void diffs.openFirstFile(c));
  useUndoKeys(!!repo && !conflict.active && !undoBlocked, ops);

  /** The three-column container: splitters write widths here */
  const panesRef = useRef<HTMLDivElement>(null);
  const find = useMemo(() => (ui.text ? { text: ui.text, regex: ui.regex, caseSensitive: ui.caseSensitive } : null), [ui]);
  const findInChanges = ui.searchIn === "changes" ? find : null;

  if (!git || !git.ok || !repo) {
    return (
      <>
        <StartScreen
          git={git}
          booting={r.booting}
          busy={r.busy}
          error={r.error}
          trust={r.trustAsk}
          onTrust={(p) => void r.trustAndOpen(p)}
          onChoose={() => void r.choose()}
          onClone={() => w.show({ clone: true })}
          onOpen={(p) => void r.open(p)}
        />
        {git?.ok && !r.booting && (
          <>
            <CloneWindow w={w} r={r} />
            {dialog}
            <Balloons after={<UpdateCard u={updates} />} />
          </>
        )}
      </>
    );
  }

  const cur = refs?.branches.find((b) => b.is_current);
  /** Every tab but the log uses the middle plus right width without commit details (diffs compare side by side and would wrap if narrow) */
  const wide = tab !== "log";
  const tree = { open: treeOpen, toggle: toggleTree };
  const openTerminal = () => void api.repoTerminal().catch((e) => setError(errOf(e).message));
  const jumpTo = () =>
    ask({
      title: t("跳到提交"),
      message: t("输入哈希前缀、分支名或标签名。跳转时会清空过滤条件。"),
      input: { initial: "", placeholder: t("如 a41f9c2、main 或 v0.4.0"), mono: true },
      confirm: t("跳到"),
      onSubmit: async (rev) => {
        if (!(await locate(rev.trim()))) return t("找不到 {0}", rev.trim());
      },
    });
  const committed = (c: CommitCreated, count: number, push: boolean, amend = false) => {
    log.selectAfterLoad({ row: 0, id: c.id });
    // The worktree diffs just committed are stale: close them
    const stale = diffs.diffTabs.filter((x) => x.kind === "worktree");
    if (stale.length) diffs.closeDiffs(stale);
    done(c.state, amend ? t("已修订上一次提交") : t("已提交 {0} 个文件", count), c.op);
    if (push) remote.pushAfterCommit();
  };
  const blame = (path: string, rev: string | null = null) => w.show({ blame: { path, rev } });

  const branchOps = branchMenuOps({ r, log, ops, w, ask });
  const menus = fileMenus({
    repo, status, ask, say, setMenu, setError, failed: r.failed, runWrite: ops.runWrite, openDiff, openFile, cmpLeft, setCmpLeft, blame,
    setPickFiles: (pickFiles) => w.show({ pickFiles }),
    onUntracked: ops.untracked,
    discard: ops.discard,
    directoryChanges: r.directoryChanges,
    moveItems: (paths) => commitPanel.current?.moveItems(paths, () => setPanel("commit")),
    showHistory: log.filterPath,
  });
  const { extra, openMenu: openCommitMenu } = commitMenus({ r, repo, log, ops, branchOps, favorites, w, say, setMenu, panelSel, openPickFiles: menus.openPickFiles });
  const commands = () =>
    paletteCommands({
      r, repo, log, ops, branchOps, conflict, fileTabs, quick, w, ask, updates, hosting, openNewPr, setTab, tree, jumpTo, openTerminal,
      panel: { open: panelOpen, toggle: togglePanel, setTab: setPanel },
    });

  return (
    <div className="window">
      <Toolbar
        repo={repo}
        onRepos={(x, y) => w.show({ repos: { x, y } })}
        onSettings={() => w.show({ settings: {} })}
        onReload={r.reload}
        onBranch={() => w.show({ branches: true })}
        onAbortMerge={ops.branches.abortMerge}
        onPalette={() => w.show({ palette: true })}
        panel={{ open: panelOpen, count: (status?.changes.length ?? 0) + (status?.untracked.length ?? 0), onToggle: togglePanel }}
        undo={{
          can: oplog.list.can_undo && !undoBlocked && !oplog.busy,
          canRedo: oplog.list.can_redo && !undoBlocked && !oplog.busy,
          undoTip: undoBlocked ? t("合并进行中：在合并窗口里撤销标记，或中止合并") : oplog.nextUndo && !oplog.nextUndo.undoable ? t("不能撤销“{0}”：{1}", tr(oplog.nextUndo.label), tr(oplog.nextUndo.reason) || t("仓库在别处被修改过")) : oplog.nextUndo ? t("撤销：{0}（⌘Z）", tr(oplog.nextUndo.label)) : t("没有可以撤销的操作"),
          redoTip: undoBlocked ? t("合并进行中") : oplog.nextRedo ? t("重做：{0}（⇧⌘Z）", tr(oplog.nextRedo.label)) : t("没有可以重做的操作"),
          onUndo: () => oplog.undo(),
          onRedo: oplog.redo,
        }}
        onShowConflicts={conflict.session && !conflict.active ? () => conflict.resume() : undefined}
        conflictLeft={conflict.session ? conflict.left : null}
        busy={r.busy}
        remote={remote}
        ahead={cur?.ahead ?? 0}
        behind={cur?.needs_force ? 0 : cur?.behind ?? 0}
        needsForce={!!cur?.needs_force}
        hasUpstream={!!cur?.upstream}
        onPullMenu={(x, y) =>
          setMenu({
            x,
            y,
            items: [
              { label: (remote.pullMode === "merge" ? "✓ " : "　 ") + t("合并方式：生成一个合并提交"), run: () => remote.setPullMode("merge") },
              { label: (remote.pullMode === "rebase" ? "✓ " : "　 ") + t("变基方式：本地提交接到远程提交之后"), run: () => remote.setPullMode("rebase") },
            ],
          })
        }
      />
      {conflict.session && conflict.active ? (
        <ConflictView
          session={conflict.session}
          repo={repo}
          onDone={(st, message, op) => {
            conflict.end();
            done(st, message, op);
          }}
          onChanged={(st) => {
            r.show(st);
            refreshStatus();
            conflict.refresh();
          }}
          onLater={conflict.hide}
          onAbort={ops.branches.abortMerge}
          onError={setError}
          onProgress={conflict.setLeft}
          command={conflict.command}
        />
      ) : (
        <div ref={panesRef} style={paneVars(settings())} className={"panes" + (wide ? " no-detail" : "") + (panelOpen ? "" : " no-panel")}>
          {/* Splitters (drag to resize): keep at least 420 px in the middle */}
          {panelOpen && (
            <Splitter name="paneLeft" host={panesRef} grow="right" min={260} max={() => (panesRef.current?.clientWidth ?? 1200) - (wide ? 0 : settings().paneRight) - 420} label={t("调整提交面板的宽度")} />
          )}
          {!wide && (
            <Splitter name="paneRight" host={panesRef} grow="left" min={260} max={() => (panesRef.current?.clientWidth ?? 1200) - (panelOpen ? settings().paneLeft : 0) - 420} label={t("调整提交详情的宽度")} />
          )}
          {/* Stays mounted while hidden or on another tab, so a half-written commit message and the checked files survive (it only resets per repository) */}
          <SidePanel
            r={r}
            repo={repo}
            ops={ops}
            w={w}
            hidden={!panelOpen}
            panel={panel}
            onPanel={setPanel}
            activeFile={tab === "file" ? fileOpen : null}
            shown={tab === "diff" ? target : null}
            openDiff={openDiff}
            onOpenFile={openFile}
            menus={menus}
            lines={lines}
            commitPanel={commitPanel}
            configKey={configKey}
            onPickedChange={setPanelSel}
            onCommitted={committed}
          />
          <main className="main">
            <div className="tabs" role="tablist">
              <button type="button" role="tab" aria-selected={tab === "log"} onClick={showLog}>
                {t("Git 日志")} <span className="dim">{log.log.total}</span>
              </button>
              <button type="button" role="tab" aria-selected={tab === "console"} onClick={() => setTab("console")}>
                {t("控制台")}
              </button>
              <button type="button" role="tab" aria-selected={tab === "terminal"} onClick={() => setTab("terminal")}>
                {t("终端")}
              </button>
              {hosting && (
                <button type="button" role="tab" aria-selected={tab === "prs"} onClick={() => setTab("prs")}>
                  {prWord(hosting)}
                </button>
              )}
              <EditorTabs
                tabs={fileTabs}
                showing={tab}
                status={status}
                onClose={closeFilesSafe}
                onReopen={fileTabs.reopen}
                onRecent={quick.openRecent}
                menuItems={(path) => ({ os: menus.osItems(path), git: menus.gitTrackingItems(path) })}
                diffs={diffs.diffTabs}
                diff={target}
                onDiff={openDiff}
                onCloseDiffs={diffs.closeDiffs}
                setMenu={setMenu}
              />
            </div>
            <LogPane
              r={r}
              repo={repo}
              log={log}
              ops={ops}
              branchOps={branchOps}
              favorites={favorites}
              w={w}
              hidden={tab !== "log"}
              tree={tree}
              panesRef={panesRef}
              setMenu={setMenu}
              onCommitMenu={openCommitMenu}
              onJumpTo={jumpTo}
              openFirstFile={diffs.openFirstFile}
            />
            {tab === "console" && <ConsoleView onToast={say} />}
            {termUsed && <TerminalView key={repo.path} ref={termRef} visible={tab === "terminal"} onExternal={openTerminal} confirmEnd={(names) => confirmEnd(names, true)} />}
            {tab === "prs" && hosting && (
              <PullRequestsView
                hosting={hosting}
                refs={refs}
                ask={ask}
                reloadKey={prKey}
                onCreate={openNewPr}
                onCheckout={(b) => (b.includes("/") && refs?.remotes.some((x) => x.name === b) ? ops.branches.checkoutRemote(b) : ops.branches.switchTo(b))}
              />
            )}
            {files.map((f) => {
              const on = tab === "file" && fileOpen === f.path;
              return (
                <div key={f.path} className="tabpanel ftab-panel" hidden={!on}>
                  <FileView
                    path={f.path}
                    at={f.at}
                    showHistory={f.chain}
                    reloadKey={ops.lfsVer}
                    worktreeRead={on ? worktreeRead : null}
                    rollback={on && rollbackPath === f.path ? rollback : undefined}
                    onLfsPull={repo.lfs ? ops.lfsPull : undefined}
                    changed={!!status && (status.changes.some((c) => c.path === f.path) || status.untracked.includes(f.path))}
                    onLocate={locate}
                  />
                </div>
              );
            })}
            {tab === "diff" && target && (
              <DiffPane r={r} diffs={diffs} target={target} lines={lines} rollback={rollback} find={findInChanges && findRegExp(findInChanges.text, findInChanges.regex, findInChanges.caseSensitive)} onLocate={locate} />
            )}
          </main>
          {wide ? null : compareBase && selected && selected.id !== compareBase && multi.length < 2 ? (
            <CompareView
              from={compareBase}
              to={selected.id}
              activePath={target?.kind === "compare" && target.to === selected.id ? target.path : null}
              onPickCommit={log.jumpToCommit}
              onOpenDiff={(path) => openDiff({ kind: "compare", from: compareBase, to: selected.id, path })}
              onExit={() => log.setCompareBase(null)}
            />
          ) : (
            <Detail
              commit={selected}
              caps={log.caps}
              ops={commits}
              branch={ops.branches.current}
              extra={extra}
              onJump={log.jumpToCommit}
              multi={multi}
              multiPick={log.multiPick}
              onClearMulti={() => log.setMulti([])}
              onSquashMany={() => rebase.squashMany(multi)}
              onDropMany={() => rebase.dropMany(multi)}
              activePath={target?.kind === "commit" && target.id === selected?.id ? target.path : null}
              onOpenDiff={(c, path) => openDiff({ kind: "commit", id: c.id, path })}
              onBlame={blame}
              onFileHistory={(p) => openFile(p, undefined, true)}
              repoName={repo.name}
              find={findInChanges}
              highlight={ui.searchIn === "message" ? find : null}
              onFilterPath={log.filterPath}
              onFileMenu={menus.commitFileMenu}
            />
          )}
        </div>
      )}
      {menu && <Menu menu={menu} onClose={() => setMenu(null)} />}
      <QuickOpen q={quick} />
      <AppWindows
        w={w}
        r={r}
        repo={repo}
        git={git}
        log={log}
        ops={ops}
        branchOps={branchOps}
        favorites={favorites}
        ask={ask}
        say={say}
        updates={updates}
        hosting={hosting}
        commands={commands}
        openFile={openFile}
        openTerminal={openTerminal}
        onTab={setTab}
        onCommitPanel={() => setPanel("commit")}
        onSettingsClosed={() => setConfigKey((k) => k + 1)}
        onPrCreated={() => setPrKey((k) => k + 1)}
      />
      {dialog}
      <Balloons after={<UpdateCard u={updates} />} />
    </div>
  );
}
