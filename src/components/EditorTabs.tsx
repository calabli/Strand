// The tabs of open files and diffs in the middle's tab strip: switch, close (middle button, Delete), drag to reorder,
// pin, and their context menus.

import { useState } from "react";
import type { WorktreeStatus } from "../api/types";
import { diffKey, type DiffTarget } from "../app/diffTarget";
import { useDirty } from "../editState";
import type { FileTab, useFileTabs } from "../app/fileTabs";
import { t } from "../i18n";
import { hintOf } from "../keymap";
import { COMMIT_ICONS } from "./commitOps";
import { TypeIcon } from "./FileRow";
import { shortId } from "./format";
import type { MenuEntry, MenuState } from "./Menu";

/** A pushpin, for pinned file tabs */
const PIN_ICON = "M5 1.5h4M5.8 1.5v4L3.5 8h7L8.2 5.5v-4M7 8v4.5";

export function EditorTabs({
  tabs,
  showing,
  status,
  onClose,
  onReopen,
  onRecent,
  menuItems,
  diffs,
  diff,
  onDiff,
  onCloseDiffs,
  setMenu,
}: {
  tabs: ReturnType<typeof useFileTabs>;
  /** The middle's tab shown now ("file" and "diff" are the ones here) */
  showing: string;
  status: WorktreeStatus | null;
  /** Close file tabs, asking about unsaved edits */
  onClose: (paths: string[]) => void;
  onReopen: () => void;
  onRecent: () => void;
  /** Menu entries for a file: opening it outside Strand, and tracking or ignoring it */
  menuItems: (path: string) => { os: MenuEntry[]; git: MenuEntry[] };
  diffs: DiffTarget[];
  /** The diff shown */
  diff: DiffTarget | null;
  onDiff: (d: DiffTarget) => void;
  onCloseDiffs: (ds: DiffTarget[]) => void;
  setMenu: (m: MenuState) => void;
}) {
  const { files, fileOpen, showFile, openFile, pinFile, moveFile, closedRef } = tabs;
  /** A file tab being dragged to a new place, and the tab it's over */
  const [dragTab, setDragTab] = useState<{ path: string; over: string | null } | null>(null);
  /** Files with unsaved edits (a dot on their tab) */
  const dirtyList = useDirty();
  return (
    <>
      {files.map((f, i) => {
        const name = f.path.slice(f.path.lastIndexOf("/") + 1);
        // Two open files with the same name: show the folder too
        const dup = files.some((g) => g !== f && g.path.slice(g.path.lastIndexOf("/") + 1) === name);
        const dir = f.path.includes("/") ? f.path.slice(0, f.path.lastIndexOf("/")) : "";
        const on = showing === "file" && fileOpen === f.path;
        const untracked = status?.untracked.includes(f.path) ?? false;
        return (
          <div
            key={f.path}
            role="tab"
            tabIndex={0}
            aria-selected={on}
            className={"ftab" + (on ? " on" : "") + (f.pinned ? " pinned" : "") + (dragTab?.over === f.path ? " drop" : "") + (untracked ? " git-untracked" : "")}
            title={status ? `${f.path} · ${t(untracked ? "Git 未跟踪" : "Git 已跟踪")}` : f.path}
            // Drag to reorder (pinned tabs stay among pinned ones, the rest after them)
            draggable
            onDragStart={(e) => {
              e.dataTransfer.effectAllowed = "move";
              e.dataTransfer.setData("text/plain", f.path);
              setDragTab({ path: f.path, over: null });
            }}
            onDragOver={(e) => {
              if (!dragTab || dragTab.path === f.path || !!files.find((g) => g.path === dragTab.path)?.pinned !== !!f.pinned) return;
              e.preventDefault();
              if (dragTab.over !== f.path) setDragTab({ ...dragTab, over: f.path });
            }}
            onDragLeave={() => dragTab?.over === f.path && setDragTab({ ...dragTab, over: null })}
            onDrop={(e) => {
              e.preventDefault();
              const from = dragTab?.path;
              setDragTab(null);
              if (!from || from === f.path) return;
              moveFile(from, f.path);
            }}
            onDragEnd={() => setDragTab(null)}
            onClick={() => showFile(f.path)}
            onMouseDown={(e) => {
              if (e.button === 1) {
                e.preventDefault();
                onClose([f.path]);
              }
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") { e.preventDefault(); showFile(f.path); }
              if (e.key === "Delete" || e.key === "Backspace") { e.preventDefault(); onClose([f.path]); }
            }}
            onContextMenu={(e) => {
              e.preventDefault();
              // Pinned tabs stay when closing others, left, right or all
              const loose = (l: FileTab[]) => l.filter((g) => !g.pinned).map((g) => g.path);
              const others = loose(files.filter((g) => g !== f));
              const left = loose(files.slice(0, i));
              const right = loose(files.slice(i + 1));
              setMenu({
                x: e.clientX,
                y: e.clientY,
                items: [
                  { label: t("关闭"), hint: hintOf("closeTab"), run: () => onClose([f.path]) },
                  { label: t("关闭其他标签页"), disabled: !others.length, run: () => onClose(others) },
                  { label: t("关闭左侧的标签页"), disabled: !left.length, run: () => onClose(left) },
                  { label: t("关闭右侧的标签页"), disabled: !right.length, run: () => onClose(right) },
                  { label: t("关闭全部文件"), disabled: !loose(files).length, why: t("只剩固定的标签页"), run: () => onClose(loose(files)) },
                  { label: t("重新打开关掉的标签页"), hint: hintOf("reopenTab"), disabled: !closedRef.current.length, why: t("还没有关过标签页"), run: onReopen },
                  "-",
                  f.pinned
                    ? { label: t("取消固定"), icon: PIN_ICON, run: () => pinFile(f.path, false) }
                    : { label: t("固定标签页"), icon: PIN_ICON, run: () => pinFile(f.path, true) },
                  { label: t("最近的文件…"), hint: hintOf("recentFiles"), run: onRecent },
                  { label: t("复制路径"), icon: COMMIT_ICONS.copy, run: () => void navigator.clipboard.writeText(f.path) },
                  ...menuItems(f.path).os,
                  { label: t("查看这个文件的历史"), icon: COMMIT_ICONS.history, run: () => openFile(f.path, undefined, true) },
                  "-",
                  ...menuItems(f.path).git,
                ],
              });
            }}
          >
            <TypeIcon path={f.path} />
            <span className="ftab-name">{name}</span>
            {dup && dir && <span className="ftab-dir dim">{dir.slice(dir.lastIndexOf("/") + 1)}</span>}
            {dirtyList.includes(f.path) && (
              <span className="ftab-dirty" title={t("有没保存的修改")} aria-label={t("有没保存的修改")}>
                ●
              </span>
            )}
            {f.pinned ? (
              <button
                type="button"
                className="ftab-x ftab-pin"
                tabIndex={-1}
                title={t("已固定，点一下取消固定")}
                aria-label={t("取消固定 {0}", name)}
                onClick={(e) => {
                  e.stopPropagation();
                  pinFile(f.path, false);
                }}
              >
                <svg width="10" height="10" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                  <path d={PIN_ICON} />
                </svg>
              </button>
            ) : (
            <button
              type="button"
              className="ftab-x"
              tabIndex={-1}
              title={t("关闭（鼠标中键）")}
              aria-label={t("关闭 {0}", name)}
              onClick={(e) => {
                e.stopPropagation();
                onClose([f.path]);
              }}
            >
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
                <path d="M2.5 2.5l5 5M7.5 2.5l-5 5" />
              </svg>
            </button>
            )}
          </div>
        );
      })}
      {diffs.map((d) => {
        const on = showing === "diff" && !!diff && diffKey(d) === diffKey(diff);
        const directory = d.kind === "worktree" ? d.directory?.slice(0, -1) : undefined;
        const name = (directory ?? d.path).split("/").pop();
        const where = d.kind === "worktree" ? t("工作区") : d.kind === "commit" ? shortId(d.id) : d.kind === "compare" ? `${shortId(d.from)}→${shortId(d.to)}` : d.kind === "shelf" ? d.name : t("对比");
        return (
          <div
            key={diffKey(d)}
            role="tab"
            tabIndex={0}
            aria-selected={on}
            className={"ftab dtab" + (on ? " on" : "")}
            title={`${directory ?? d.path} · ${where}`}
            onClick={() => (on ? undefined : onDiff(d))}
            onMouseDown={(e) => {
              if (e.button === 1) {
                e.preventDefault();
                onCloseDiffs([d]);
              }
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                onDiff(d);
              }
              if (e.key === "Delete" || e.key === "Backspace") {
                e.preventDefault();
                onCloseDiffs([d]);
              }
            }}
            onContextMenu={(e) => {
              e.preventDefault();
              setMenu({
                x: e.clientX,
                y: e.clientY,
                items: [
                  { label: t("关闭"), hint: hintOf("closeTab"), run: () => onCloseDiffs([d]) },
                  { label: t("关闭其他差异"), disabled: diffs.length < 2, run: () => onCloseDiffs(diffs.filter((x) => x !== d)) },
                  { label: t("关闭全部差异"), run: () => onCloseDiffs(diffs) },
                ],
              });
            }}
          >
            <span className="ftab-name">{t("差异 ·")} {name}</span>
            <span className="ftab-dir dim">{where}</span>
            <button
              type="button"
              className="ftab-x"
              tabIndex={-1}
              title={t("关闭（鼠标中键）")}
              aria-label={t("关闭 {0}", `${name}`)}
              onClick={(e) => {
                e.stopPropagation();
                onCloseDiffs([d]);
              }}
            >
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
                <path d="M2.5 2.5l5 5M7.5 2.5l-5 5" />
              </svg>
            </button>
          </div>
        );
      })}
    </>
  );
}
