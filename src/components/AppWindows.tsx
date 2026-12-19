// Every window, dialog and pop-up over the main window, drawn when app/windows.ts says it's open.

import { api, errOf, revealPath } from "../api/commands";
import type { GitInfo, Hosting, RepoState } from "../api/types";
import type { BranchMenuOps } from "../app/branchMenus";
import type { LogState } from "../app/logState";
import type { Ask, Operations } from "../app/operations";
import type { Repository, Say } from "../app/repository";
import type { Windows } from "../app/windows";
import { t } from "../i18n";
import { ApplyPatch } from "./ApplyPatch";
import { NoteHistory } from "./Balloons";
import { BlameWindow } from "./BlameWindow";
import type { useFavorites } from "./branchOps";
import { BranchPopup } from "./BranchPopup";
import { CleanBranches } from "./CleanBranches";
import { CommandPalette, type PaletteCommand } from "./CommandPalette";
import { COMMIT_ICONS } from "./commitOps";
import { PatchWindow, TreeWindow } from "./compareTools";
import { shortId } from "./format";
import { HooksWindow } from "./HooksWindow";
import { MaintenanceWindow } from "./MaintenanceWindow";
import { PickFiles } from "./PickFiles";
import { PluginsWindow } from "./PluginsWindow";
import { CreatePr, prNo } from "./PullRequests";
import { ReflogWindow } from "./ReflogWindow";
import { PullPanel, PushDialog } from "./remoteOps";
import { RemotesWindow } from "./RemotesWindow";
import { RepoPopup, SettingsWindow } from "./RepoAndSettings";
import { SparseWindow } from "./SparseWindow";
import { StatsWindow } from "./StatsWindow";
import type { useUpdates } from "./updates";
import { UpstreamPicker } from "./UpstreamPicker";
import { CloneDialog, WorktreeDialog } from "./worktreeClone";

/** Clone a repository, also from the welcome page */
export function CloneWindow({ w, r: { repo, open } }: { w: Windows; r: Repository }) {
  if (!w.clone) return null;
  return (
    <CloneDialog
      defaultDir={repo ? repo.path.replace(/[\\/][^\\/]*[\\/]?$/, "") : null}
      onClose={() => w.show({ clone: false })}
      onDone={(p) => {
        w.show({ clone: false });
        void open(p);
      }}
    />
  );
}

interface Props {
  w: Windows;
  r: Repository;
  repo: RepoState;
  git: GitInfo;
  log: LogState;
  ops: Operations;
  branchOps: BranchMenuOps;
  favorites: ReturnType<typeof useFavorites>;
  ask: Ask;
  say: Say;
  updates: ReturnType<typeof useUpdates>;
  hosting: Hosting | null;
  /** Command palette commands, made when it opens */
  commands: () => PaletteCommand[];
  openFile: (path: string, at?: { line: number; rev: string | null }) => void;
  openTerminal: () => void;
  onTab: (tab: "log" | "prs") => void;
  /** Show the commit panel */
  onCommitPanel: () => void;
  onSettingsClosed: () => void;
  onPrCreated: () => void;
}

export function AppWindows({ w, r, repo, git, log, ops, branchOps, favorites, ask, say, updates, hosting, commands, openFile, openTerminal, onTab, onCommitPanel, onSettingsClosed, onPrCreated }: Props) {
  const { refs, status, done, failed, setError } = r;
  const { remote } = ops;
  return (
    <>
      {w.branches && (
        <BranchPopup
          refs={refs}
          ops={branchOps}
          favs={favorites.favs}
          toggleFav={favorites.toggle}
          merging={repo.state !== "normal"}
          common={(() => {
            const cur = refs?.branches.find((b) => b.is_current);
            const normal = repo.state === "normal";
            const busy = !!remote.running;
            return [
              { key: "pull", label: t("更新项目（拉取）"), icon: COMMIT_ICONS.pull, run: () => remote.pull(), disabled: !normal || !cur?.upstream || busy, why: busy ? t("另一个网络操作还在进行") : !normal ? t("合并或变基还没完成") : t("这个分支没有跟踪的远程分支") },
              {
                key: "commit",
                label: t("提交…"),
                icon: COMMIT_ICONS.commit,
                run: () => {
                  onCommitPanel();
                  window.setTimeout(() => document.querySelector<HTMLTextAreaElement>(".cp-compose textarea")?.focus(), 50);
                },
                disabled: !status?.changes.length,
                why: t("没有改动"),
              },
              { key: "push", label: t("推送…"), icon: COMMIT_ICONS.push, run: () => remote.openPush(), disabled: repo.head.kind !== "branch" || busy, why: busy ? t("另一个网络操作还在进行") : t("现在不在任何分支上") },
              { key: "fetch", label: t("抓取"), icon: COMMIT_ICONS.fetch, run: () => remote.fetch(), disabled: busy, why: t("另一个网络操作还在进行") },
            ];
          })()}
          onShowOnly={(name) => log.setUi((u) => ({ ...u, branch: name }))}
          onClose={() => w.show({ branches: false })}
        />
      )}
      {ops.rebase.window}
      {w.remotes && (
        <RemotesWindow
          onClose={() => w.show({ remotes: false })}
          done={done}
          confirmRemove={(name, go) =>
            ask({
              title: t("删除远程 {0}", name),
              message: t("只删掉本地记下的这个远程和它的远程分支，远程仓库本身不受影响；跟踪它的本地分支不再有跟踪分支。之后可以重新添加。"),
              confirm: t("删除"),
              danger: true,
              onSubmit: () => go(),
            })
          }
        />
      )}
      {w.reflog && (
        <ReflogWindow
          onClose={() => w.show({ reflog: false })}
          onLocate={(id) => log.locate(id)}
          onBranch={(id) => ops.branches.create({ rev: id, label: shortId(id) })}
          onCheckout={(id) => ops.runWrite(api.checkoutDetached(id), t("已检出 {0}，现在不在任何分支上", shortId(id)))}
          say={say}
          busy={repo.state !== "normal"}
        />
      )}
      {w.pickFiles && <PickFiles {...w.pickFiles} onClose={() => w.show({ pickFiles: null })} done={done} failed={failed} say={say} />}
      {w.applying && <ApplyPatch initial={w.applying} onClose={() => w.show({ applying: null })} done={done} failed={failed} say={say} />}
      {w.patch && <PatchWindow title={w.patch.title} text={w.patch.text} name={w.patch.name} onClose={() => w.show({ patch: null })} say={say} />}
      {w.upstream && <UpstreamPicker branch={w.upstream} remotes={refs?.remotes ?? []} done={done} setError={setError} onClose={() => w.show({ upstream: null })} />}
      {w.cleanInto && (
        <CleanBranches branches={refs?.branches ?? []} into={w.cleanInto} onClose={() => w.show({ cleanInto: null })} done={done} />
      )}
      {w.repos && (
        <RepoPopup
          x={w.repos.x}
          y={w.repos.y}
          current={repo.path}
          onOpen={r.open}
          onBrowse={r.choose}
          onClone={() => w.show({ clone: true })}
          onTerminal={openTerminal}
          onStats={() => w.show({ stats: "contrib" })}
          onMaintenance={() => w.show({ maintenance: true })}
          onHooks={() => w.show({ hooks: true })}
          onOpenNew={(p) => void api.openNewWindow(p).catch((e) => setError(errOf(e).message))}
          onReveal={() => void revealPath(repo.path).catch((e) => setError(errOf(e).message))}
          onClose={() => w.show({ repos: null })}
        />
      )}
      <CloneWindow w={w} r={r} />
      {w.worktree && (
        <WorktreeDialog
          repoPath={repo.path}
          refs={refs}
          branch={w.worktree.branch}
          onClose={() => w.show({ worktree: null })}
          onDone={(path, branch, created, r) => {
            w.show({ worktree: null });
            const dir = path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? path;
            done(r.state, created ? t("已在 {0} 新建分支 {1} 并检出", dir, branch) : t("已在 {0} 检出 {1}", dir, branch), r.op);
          }}
        />
      )}
      {w.settings && (
        <SettingsWindow
          git={git}
          repoOpen
          section={w.settings.section}
          version={updates.version}
          onCheckUpdate={() => updates.check(true)}
          onClose={() => {
            w.show({ settings: null });
            onSettingsClosed();
          }}
          onRemotes={() => w.show({ settings: null, remotes: true })}
        />
      )}
      {w.palette && <CommandPalette commands={commands()} onPickCommit={(id) => log.locate(id)} onClose={() => w.show({ palette: false })} />}
      {w.blame && <BlameWindow path={w.blame.path} rev={w.blame.rev} onClose={() => w.show({ blame: null })} onJump={(id) => log.locate(id)} />}
      {w.treeOf && <TreeWindow id={w.treeOf.id} title={w.treeOf.title} onClose={() => w.show({ treeOf: null })} />}
      {w.maintenance && <MaintenanceWindow onClose={() => w.show({ maintenance: false })} onToast={say} />}
      {w.hooks && <HooksWindow onClose={() => w.show({ hooks: false })} onToast={say} />}
      {w.plugins && <PluginsWindow onClose={() => w.show({ plugins: false })} onToast={say} />}
      {w.sparse && (
        <SparseWindow
          onClose={() => w.show({ sparse: false })}
          onApplied={(s) => {
            // Files appeared or went away on disk: re-read everything that shows them
            void r.reload();
            say({
              kind: "success",
              title: s.enabled ? t("已切换到稀疏检出") : t("已检出全部文件"),
              body: s.enabled ? t("检出了 {0} 个目录，{1} / {2} 个文件", s.dirs.length, s.checked_out.toLocaleString(), s.total_files.toLocaleString()) : t("{0} 个文件都在磁盘上了", s.total_files.toLocaleString()),
            });
          }}
        />
      )}
      {w.stats && (
        <StatsWindow
          repo={repo.path}
          branch={repo.head.branch ?? t("分离头指针")}
          view={w.stats}
          onClose={() => w.show({ stats: null })}
          onAuthor={(a) => {
            w.show({ stats: null });
            onTab("log");
            log.setUi((u) => ({ ...u, authors: [{ name: a.name, email: a.email, count: a.commits }], authorRule: null }));
          }}
          onOpenFile={(p, line) => {
            w.show({ stats: null });
            openFile(p, { line, rev: null });
          }}
        />
      )}
      {w.newPr && hosting && (
        <CreatePr
          hosting={hosting}
          refs={refs}
          lastTitle={w.newPr.title}
          lastBody={w.newPr.body}
          ask={ask}
          onClose={() => w.show({ newPr: null })}
          onCreated={(p) => {
            onPrCreated();
            onTab("prs");
            say(t("已创建 {0}", prNo(hosting, p.number) + " " + p.title));
          }}
        />
      )}
      {remote.push && <PushDialog p={remote.push} onPush={remote.doPush} onClose={remote.closePush} onRemote={remote.pickPushRemote} />}
      {remote.pullPanel && <PullPanel p={remote.pullPanel} onMode={remote.previewMode} onStart={remote.startPull} onAbort={remote.abortPull} />}
      {w.history && <NoteHistory onClose={() => w.show({ history: false })} />}
    </>
  );
}
