// The log tab: the branch tree, the filters, the list of commits and the timeline of operations.

import { useRef, type RefObject } from "react";
import type { Commit, RepoState } from "../api/types";
import type { BranchMenuOps } from "../app/branchMenus";
import type { LogState } from "../app/logState";
import type { Operations } from "../app/operations";
import type { Repository } from "../app/repository";
import type { Windows } from "../app/windows";
import { t } from "../i18n";
import { BisectBar } from "./BisectBar";
import type { useFavorites } from "./branchOps";
import { BranchTree } from "./BranchTree";
import { isFiltered, LogFilterBar } from "./LogFilterBar";
import { LogView } from "./LogView";
import type { MenuState } from "./Menu";
import { Timeline } from "./oplog";
import { Splitter } from "./Splitter";

interface Props {
  r: Repository;
  repo: RepoState;
  log: LogState;
  ops: Operations;
  branchOps: BranchMenuOps;
  favorites: ReturnType<typeof useFavorites>;
  w: Windows;
  hidden: boolean;
  /** The branch tree */
  tree: { open: boolean; toggle: () => void };
  /** The container the splitters write widths to */
  panesRef: RefObject<HTMLDivElement | null>;
  setMenu: (m: MenuState) => void;
  onCommitMenu: (c: Commit, x: number, y: number) => void;
  onJumpTo: () => void;
  openFirstFile: (c: Commit) => void;
}

export function LogPane({ r, repo, log, ops, branchOps, favorites, w, hidden, tree, panesRef, setMenu, onCommitMenu, onJumpTo, openFirstFile }: Props) {
  const logSplitRef = useRef<HTMLDivElement>(null);
  const { refs } = r;
  const { remote, oplog, commits, rebase, bisect } = ops;
  const { ui, setUi, selected, caps, multi, multiPick } = log;
  const cur = refs?.branches.find((b) => b.is_current);
  return (
      <div className="tabpanel log-split" ref={logSplitRef} hidden={hidden}>
        {tree.open && (
          <Splitter
            name="paneTree"
            host={panesRef}
            grow="right"
            min={160}
            max={() => Math.min(480, (logSplitRef.current?.clientWidth ?? 800) - 360)}
            label={t("调整分支树的宽度")}
          />
        )}
        {tree.open && (
          <BranchTree
            refs={refs}
            ops={branchOps}
            favs={favorites.favs}
            toggleFav={favorites.toggle}
            merging={repo.state !== "normal"}
            picked={ui.branch}
            onPick={(name) => setUi((u) => ({ ...u, branch: u.branch === name ? null : name }))}
            onLocate={log.locate}
            onMenu={(x, y, items) => setMenu({ x, y, items })}
            onPushTag={remote.pushTag}
            onRemotes={() => w.show({ remotes: true })}
            subs={ops.subs}
            remote={{
              fetch: () => remote.fetch(),
              pull: () => remote.pull(),
              pullWhy: repo.state !== "normal" ? t("合并还没完成") : repo.head.kind !== "branch" ? t("现在不在任何分支上") : !cur?.upstream ? t("这个分支没有跟踪的远程分支") : null,
            }}
          />
        )}
        <div className="log-col">
        <LogFilterBar
          key={repo.path}
          ui={ui}
          onChange={setUi}
          refs={refs}
          treeOpen={tree.open}
          onToggleTree={tree.toggle}
          onJump={onJumpTo}
          onRebase={() => rebase.open()}
          onRefresh={() => {
            r.renewLog(repo.path);
            r.refreshRefs();
          }}
          pick={
            multi.length >= 2
              ? { run: () => commits.cherryPick(multi), ok: !!multiPick?.ok, why: multiPick?.why ?? t("正在读取…"), count: multi.length }
              : selected
                ? { run: () => commits.cherryPick([selected.id]), ok: !!caps?.cherry_pick.ok, why: caps ? caps.cherry_pick.why : t("正在读取…"), count: 1 }
                : { run: () => {}, ok: false, why: t("先选中一个提交"), count: 0 }
          }
          compareBase={log.compareBase}
          onExitCompare={() => log.setCompareBase(null)}
          // A bad author-rule regex gets a different message from the core layer; don't mark the search box red
          badRegex={log.log.error?.code === "INVALID_REGEX" && log.log.error.message === "正则表达式写得不对"}
          focus={log.focusSearch}
        />
        <BisectBar b={bisect} onLocate={(id) => log.locate(id)} />
        <LogView
          log={log.log}
          filtered={isFiltered(ui)}
          scrollKey={log.queryKey}
          onClearFilter={log.clearFilter}
          highlight={ui.text && ui.searchIn === "message" ? { text: ui.text, regex: ui.regex, caseSensitive: ui.caseSensitive } : undefined}
          selected={selected?.id ?? null}
          multi={log.multiSet}
          onSelect={log.pick}
          onOpen={(c) => void openFirstFile(c)}
          jump={log.jump}
          onJumpRow={log.goRow}
          headId={repo.head.commit ?? null}
          currentBranch={repo.head.kind === "branch" ? repo.head.branch ?? null : null}
          onExpand={() => setUi((u) => ({ ...u, collapse: false }))}
          onMenu={onCommitMenu}
        />
        <Timeline oplog={oplog} disabled={ops.undoBlocked} onReflog={() => w.show({ reflog: true })} />
        </div>
      </div>
  );
}
