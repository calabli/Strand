// The diff tab: what is compared decides what can be done there (checking lines, editing, rolling back, blame).

import { useEffect } from "react";
import type { DiffTarget } from "../app/diffTarget";
import type { DiffTabs } from "../app/diffTabs";
import type { LineSelection } from "../app/lines";
import type { Repository } from "../app/repository";
import { t } from "../i18n";
import { DiffView } from "./DiffView";
import { shortId } from "./format";
import type { RollbackControls } from "./lineRollback";

/** What the two sides are, shown above the diff */
function sourceOf(target: DiffTarget) {
  switch (target.kind) {
    case "worktree":
      return target.directory ? t("目录改动 · {0}", target.directory.slice(0, -1)) : t("工作区");
    case "compare":
      return t("比较 {0} → {1}", shortId(target.from), shortId(target.to));
    case "shelf":
      return t("暂存架“{0}”", target.name);
    case "texts":
      return t("{0} ↔ {1}", target.left.label, target.right.label);
    case "commit":
      return t("提交 {0}", shortId(target.id));
  }
}

/** The revisions to blame on each side; null when they aren't in Git */
function blameSidesOf(target: DiffTarget) {
  const { path } = target;
  switch (target.kind) {
    case "commit":
      return { left: { path, rev: `${target.id}^` }, right: { path, rev: target.id } };
    case "compare":
      return { left: { path, rev: target.from }, right: { path, rev: target.to } };
    case "worktree":
      return { left: { path, rev: "HEAD" }, right: { path, rev: null } };
    default:
      return null;
  }
}

interface Props {
  r: Repository;
  diffs: DiffTabs;
  target: DiffTarget;
  lines: LineSelection;
  rollback?: RollbackControls;
  /** Marked in the diff: what the log's filter searches changes for */
  find: RegExp | null;
  onLocate: (id: string) => void;
}

export function DiffPane({ r, diffs, target, lines, rollback, find, onLocate }: Props) {
  const { diff } = diffs;
  const change = r.status?.changes.find((c) => c.path === target.path)?.status;
  const { syncStamp } = lines;
  useEffect(() => {
    if (target.kind === "worktree" && diff.pickStamp) syncStamp(target.path, diff.pickStamp);
  }, [target.kind, target.path, diff.pickStamp, syncStamp]);
  return (
    <DiffView
      diff={diff.data}
      rollback={target.kind === "worktree" ? rollback : undefined}
      worktreeRead={target.kind === "worktree" ? r.worktreeRead : undefined}
      loading={diff.loading}
      error={diff.error}
      source={sourceOf(target)}
      pick={
        // Git LFS files are committed whole: their diff shows the real content, which doesn't map to the stored pointer line by line
        target.kind === "worktree" && !diff.data?.lfs && change === "M"
          ? {
              excluded: new Set(lines.lineSel[target.path]?.excluded ?? []),
              onToggle: (keys, on, all) => lines.toggleLines(target.path, keys, on, all, diff.pickStamp),
              keys: diff.pickKeys,
            }
          : undefined
      }
      onClose={() => diffs.closeDiffs([target])}
      find={find}
      files={diffs.fileNav}
      readOnly={target.kind !== "worktree"}
      blameSides={blameSidesOf(target)}
      imageSides={
        target.kind === "texts"
          ? { left: target.left.file ? { path: target.left.file, rev: null } : null, right: target.right.file ? { path: target.right.file, rev: null } : null }
          : null
      }
      onLocate={onLocate}
      editable={
        target.kind === "worktree" && change !== "D"
          ? {
              path: target.path,
              onSaved: () => {
                diffs.loadDiff(target, true);
                r.refreshStatus();
              },
            }
          : null
      }
    />
  );
}
