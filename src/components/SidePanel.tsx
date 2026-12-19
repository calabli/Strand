// The panel on the left: committing changes, the shelf, stashes and the project's files.

import type { Ref } from "react";
import { api } from "../api/commands";
import type { CommitCreated, RepoState, Selection } from "../api/types";
import type { DiffTarget } from "../app/diffTarget";
import type { fileMenus } from "../app/fileMenus";
import type { LineSelection } from "../app/lines";
import type { Operations } from "../app/operations";
import { msgOf, type Repository } from "../app/repository";
import type { Windows } from "../app/windows";
import { t } from "../i18n";
import { CommitPanel, type CommitPanelActions } from "./CommitPanel";
import { ProjectFiles } from "./ProjectFiles";
import { ShelfPanel, StashPanel } from "./stashShelf";

export type PanelTab = "commit" | "shelf" | "stash" | "files";

interface Props {
  r: Repository;
  repo: RepoState;
  ops: Operations;
  w: Windows;
  hidden: boolean;
  panel: PanelTab;
  onPanel: (tab: PanelTab) => void;
  /** The file and the diff shown in the middle, marked in the lists */
  activeFile: string | null;
  shown: DiffTarget | null;
  openDiff: (d: DiffTarget) => void;
  onOpenFile: (path: string) => void;
  menus: Pick<ReturnType<typeof fileMenus>, "projectFileMenu" | "projectDirectoryMenu" | "fileMenu">;
  lines: LineSelection;
  commitPanel: Ref<CommitPanelActions>;
  /** Bumped when settings close, so the commit identity is read again */
  configKey: number;
  onPickedChange: (sel: Selection) => void;
  onCommitted: (c: CommitCreated, files: number, push: boolean, amend?: boolean) => void;
}

export function SidePanel({ r, repo, ops, w, hidden, panel, onPanel, activeFile, shown, openDiff, onOpenFile, menus, lines, commitPanel, configKey, onPickedChange, onCommitted }: Props) {
  const { status, refs, logKey, directoryChanges, refreshStatus, done } = r;
  const { shelves } = ops;
  return (
    <aside className="commit-panel" hidden={hidden}>
      <div className="ptabs" role="tablist">
        {(
          [
            ["commit", t("提交"), 0],
            ["shelf", t("暂存架"), shelves.shelves.length],
            ["stash", t("贮藏"), shelves.stashes.length],
            ["files", t("文件"), 0],
          ] as const
        ).map(([k, label, n]) => (
          <button key={k} type="button" role="tab" aria-selected={panel === k} onClick={() => onPanel(k)}>
            {label}
            {n > 0 && <span className="dim"> {n}</span>}
          </button>
        ))}
      </div>
      {panel === "files" && (
        <ProjectFiles
          status={status}
          directoryChanges={directoryChanges}
          active={activeFile}
          reloadKey={`${logKey}|${status?.untracked.length ?? 0}|${status?.changes.length ?? 0}`}
          refs={refs}
          onOpen={onOpenFile}
          onMenu={menus.projectFileMenu}
          onDirectoryMenu={menus.projectDirectoryMenu}
          onSparse={() => w.show({ sparse: true })}
        />
      )}
      {panel === "shelf" && (
        <ShelfPanel
          ops={shelves}
          disabled={repo.state !== "normal"}
          activePath={shown?.kind === "shelf" ? `${shown.id}:${shown.path}` : null}
          onOpenDiff={(e, path) => openDiff({ kind: "shelf", id: e.id, name: e.name, path })}
        />
      )}
      {panel === "stash" && (
        <StashPanel
          ops={shelves}
          disabled={repo.state !== "normal"}
          activePath={shown?.kind === "commit" ? `${shown.id}:${shown.path}` : null}
          onOpenDiff={(id, path) => openDiff({ kind: "commit", id, path })}
        />
      )}
      <div className="ppane" hidden={panel !== "commit"}>
      <CommitPanel
        key={repo.path}
        ref={commitPanel}
        configKey={configKey}
        onOpenGitSettings={() => w.show({ settings: { section: "git" } })}
        repoPath={repo.path}
        onRefresh={() => refreshStatus()}
        onWritten={done}
        onShelve={(paths, askName) => shelves.shelve(paths, askName, status?.untracked ?? [])}
        onPickedChange={onPickedChange}
        lineSel={lines.lineSel}
        onClearLines={lines.clearLines}
        onDiscard={ops.discard}
        onUntracked={ops.untracked}
        onBlame={(path) => w.show({ blame: { path, rev: null } })}
        onFileMenu={menus.fileMenu}
        onUntrackedAll={ops.deleteAllUntracked}
        onApplyPatch={() => w.show({ applying: { text: "" } })}
        onPatch={(sel) => w.showPatch(t("{0} 个文件的补丁", sel.files.length), api.patchWorktree(sel), "changes.patch", (e) => r.setError(msgOf(e)))}
        onStash={() => shelves.stash(status?.untracked ?? [])}
        status={status}
        disabled={repo.state !== "normal"}
        activePath={shown?.kind === "worktree" ? shown.path : null}
        onOpenDiff={(path) => openDiff({ kind: "worktree", path })}
        onCommitted={onCommitted}
      />
      </div>
    </aside>
  );
}
