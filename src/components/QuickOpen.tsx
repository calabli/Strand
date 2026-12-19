// Opening files from a palette: by name (⇧⌘O), the recent ones (⌘E), and picking one of several definitions or usages
// found by code navigation, which also goes back and forward (⌘[ ⌘]).

import { useEffect, useRef, useState } from "react";
import type { FileTabs } from "../app/fileTabs";
import { msgOf, type Say } from "../app/repository";
import { overlayOpen, useKeydown } from "../app/shortcuts";
import { t } from "../i18n";
import { matches } from "../keymap";
import { goBack, goForward, jump as navJump, setNavHost, type Place } from "../nav";
import { fuzzy, projectList, type Loc } from "../symbols";
import { Palette } from "./Palette";

export function useQuickOpen(hasRepo: boolean, fileTabs: FileTabs, { say, setError }: { say: Say; setError: (message: string) => void }) {
  const { openFile } = fileTabs;
  const [recentFiles, setRecentFiles] = useState(false);
  const [recentQ, setRecentQ] = useState("");
  const [jumpPick, setJumpPick] = useState<{ title: string; locs: Loc[]; from: Place | null; note?: string } | null>(null);
  const [jumpQ, setJumpQ] = useState("");
  const [goFile, setGoFile] = useState<string[] | null>(null);
  const [goFileQ, setGoFileQ] = useState("");
  const host = useRef({ openFile, say });
  host.current = { openFile, say };
  useEffect(() => {
    setNavHost({
      open: (to) => host.current.openFile(to.path, { line: to.line, rev: to.rev ?? null, anchor: to.anchor }),
      pick: (title, locs, from, note) => {
        setJumpQ("");
        setJumpPick({ title, locs, from, note });
      },
      say: (text) => host.current.say(text),
    });
    return () => setNavHost(null);
  }, []);
  const openByName = () => {
    setGoFileQ("");
    setGoFile([]);
    projectList().then(setGoFile, (e) => {
      setGoFile(null);
      setError(msgOf(e));
    });
  };
  const openRecent = () => {
    setRecentQ("");
    setRecentFiles(true);
  };
  useKeydown(hasRepo, (e) => {
    if (overlayOpen()) return;
    if (matches(e, "recentFiles")) {
      e.preventDefault();
      openRecent();
      return;
    }
    const b = matches(e, "navBack");
    const f = matches(e, "navForward");
    const g = matches(e, "goFile");
    if (!b && !f && !g) return;
    // The code editor uses ⌘[ ⌘] for indentation; text fields keep their keys
    if (e.defaultPrevented) return;
    if ((e.target as HTMLElement).closest?.("input, textarea, [contenteditable=true]") && !g) return;
    e.preventDefault();
    if (b) goBack();
    else if (f) goForward();
    else openByName();
  });
  return { fileTabs, openByName, openRecent, recentFiles, setRecentFiles, recentQ, setRecentQ, jumpPick, setJumpPick, jumpQ, setJumpQ, goFile, setGoFile, goFileQ, setGoFileQ };
}

/** The palettes of `useQuickOpen` */
export function QuickOpen({ q: s }: { q: ReturnType<typeof useQuickOpen> }) {
  const { recentFiles, setRecentFiles, recentQ, setRecentQ, jumpPick, setJumpPick, jumpQ, setJumpQ, goFile, setGoFile, goFileQ, setGoFileQ } = s;
  const { files, fileUsed, closedRef, openFile } = s.fileTabs;
  return (
    <>
      {jumpPick && (
        <Palette
          label={jumpPick.title}
          placeholder={t("在结果里筛选")}
          query={jumpQ}
          onQuery={setJumpQ}
          empty={t("没有结果")}
          onClose={() => setJumpPick(null)}
          className="jump-pick"
          footer={jumpPick.note ? <p className="pal-note dim small">{jumpPick.note}</p> : undefined}
          rows={(() => {
            const q = jumpQ.trim().toLowerCase();
            return jumpPick.locs
              .filter((l) => !q || (l.path + " " + l.text).toLowerCase().includes(q))
              .slice(0, 500)
              .map((l) => ({
                key: `${l.path}:${l.line}`,
                section: l.path,
                prefix: String(l.line),
                label: l.text.trim().slice(0, 200) || " ",
                detail: l.kind === "def" ? t("定义") : undefined,
                run: () => {
                  setJumpPick(null);
                  navJump({ path: l.path, line: l.line }, jumpPick.from);
                },
              }));
          })()}
        />
      )}
      {goFile && (
        <Palette
          label={t("按名字打开文件")}
          placeholder={t("输入文件名的一部分，比如 fileview 或 src/app")}
          query={goFileQ}
          onQuery={setGoFileQ}
          empty={goFile.length ? t("没有匹配的文件") : t("正在读取文件列表…")}
          onClose={() => setGoFile(null)}
          rows={(() => {
            const q = goFileQ.trim();
            const used = fileUsed.current;
            const recent = [...files].sort((a, b) => (used.get(b.path) ?? 0) - (used.get(a.path) ?? 0)).map((f) => f.path);
            const list = q ? fuzzy(q, goFile) : recent;
            return list.map((p) => ({
              key: p,
              section: q ? undefined : t("打开的文件"),
              label: p.slice(p.lastIndexOf("/") + 1),
              detail: p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : "",
              run: () => {
                setGoFile(null);
                openFile(p);
              },
            }));
          })()}
        />
      )}
      {recentFiles && (
        <Palette
          label={t("最近的文件")}
          placeholder={t("搜索最近的文件")}
          query={recentQ}
          onQuery={setRecentQ}
          empty={t("没有最近的文件")}
          onClose={() => setRecentFiles(false)}
          rows={(() => {
            const q = recentQ.trim().toLowerCase();
            const used = fileUsed.current;
            const open = [...files].sort((a, b) => (used.get(b.path) ?? 0) - (used.get(a.path) ?? 0)).map((f) => f.path);
            const closed = [...closedRef.current].reverse().filter((p) => !open.includes(p));
            const row = (p: string, section: string) => ({
              key: section + p,
              section,
              label: p.slice(p.lastIndexOf("/") + 1),
              detail: p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : "",
              run: () => {
                setRecentFiles(false);
                openFile(p);
              },
            });
            return [...open.map((p) => row(p, t("打开的文件"))), ...closed.map((p) => row(p, t("最近关掉的")))].filter((r) => !q || (r.detail + "/" + r.label).toLowerCase().includes(q));
          })()}
        />
      )}
    </>
  );
}
