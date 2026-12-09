// Statistics of the repository (command palette and the repository menu), in two views:
// - contributions of the current branch: totals, commits per month, when commits are made (weekday × hour), and a table
//   of authors. Clicking an author filters the log to them. One series per chart, in the accent color; magnitude in the
//   heat map is one hue from light to dark.
// - lines of code by language in the working tree: code, comment and blank lines per language, and their totals.
// - function complexity in the working tree: cyclomatic complexity, length and parameters of each function, the ones over
//   the limits listed (clicking one opens the file at it), and a summary per language.
// All three share the folder filter and the rules for generated files.

import { useEffect, useMemo, useRef, useState } from "react";
import { api, errOf } from "../api/commands";
import type { AuthorStats, CodeLines, Complexity, ComplexityLimits, Contributions, FunctionInfo } from "../api/types";
import { Avatar } from "./Detail";
import { useReturnFocus } from "./focus";
import { formatTime } from "./format";
import { t, tr } from "../i18n";
import {
  type Range,
  limitValue,
  setStatsAllFiles,
  setStatsExclude,
  setStatsLimits,
  setStatsRange,
  statsAllFiles,
  statsExclude,
  statsLimits,
  statsRange,
  useStatsPrefs,
} from "../statsPrefs";

export type StatsView = "contrib" | "lines" | "complexity";
const RANGES: { k: Range; label: () => string }[] = [
  { k: "30", label: () => t("30 天") },
  { k: "90", label: () => t("90 天") },
  { k: "365", label: () => t("1 年") },
  { k: "all", label: () => t("全部") },
];
/** The rule lines that count: not blank, not comments */
const rules = (text: string) => text.split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
const WEEKDAYS = () => [t("周一"), t("周二"), t("周三"), t("周四"), t("周五"), t("周六"), t("周日")];

const num = (n: number) => n.toLocaleString();
const day = (s: number) => formatTime(s).slice(0, 10);

interface Tip {
  x: number;
  y: number;
  lines: string[];
}

export function StatsWindow({
  repo,
  branch,
  view: initialView,
  onClose,
  onAuthor,
  onOpenFile,
}: {
  repo: string;
  branch: string;
  view: StatsView;
  onClose: () => void;
  onAuthor: (a: AuthorStats) => void;
  /** Open a file at a line (a function in the complexity view) */
  onOpenFile: (path: string, line: number) => void;
}) {
  useReturnFocus();
  const [view, setView] = useState<StatsView>(initialView);
  // Shared with the other windows: a change there shows here too
  useStatsPrefs();
  const range = statsRange();
  const allFiles = statsAllFiles();
  const excludeText = statsExclude(repo).join("\n");
  const exclude = useMemo(() => (excludeText ? excludeText.split("\n") : []), [excludeText]);
  const limitsKey = JSON.stringify(statsLimits());
  const limits = useMemo<ComplexityLimits>(() => JSON.parse(limitsKey), [limitsKey]);
  /** Only this folder or file: what's typed, and what's counted (after a pause in typing, or Enter) */
  const [pathInput, setPathInput] = useState("");
  const [path, setPath] = useState("");
  const [draft, setDraft] = useState(excludeText);
  // Rules changed in another window: show them, unless this window's are being edited
  const shownRules = useRef(excludeText);
  useEffect(() => {
    setDraft((d) => (rules(d).join("\n") === shownRules.current ? excludeText : d));
    shownRules.current = excludeText;
  }, [excludeText]);
  const [rulesOpen, setRulesOpen] = useState(false);
  const [data, setData] = useState<Contributions | null>(null);
  const [lines, setLines] = useState<CodeLines | null>(null);
  const [cx, setCx] = useState<Complexity | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  /** What each view's data was counted for: switching views doesn't count again unless something changed */
  const counted = useRef<Record<StatsView, string | null>>({ contrib: null, lines: null, complexity: null });
  const [tip, setTip] = useState<Tip | null>(null);
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const options = { all_files: allFiles, exclude, path: path || null };
    const key = JSON.stringify(view === "contrib" ? [range, options] : view === "complexity" ? [limits, options] : options);
    if (counted.current[view] === key) {
      setLoading(false);
      setError(null);
      return;
    }
    let live = true;
    setLoading(true);
    setError(null);
    const done = () => {
      counted.current[view] = key;
      setLoading(false);
    };
    const fail = (e: unknown) => live && (setError(errOf(e).message), setLoading(false));
    if (view === "contrib") {
      const since = range === "all" ? null : Math.floor(Date.now() / 1000) - Number(range) * 86400;
      api.contributions(since, options).then((d) => live && (setData(d), done()), fail);
    } else if (view === "complexity") {
      api.complexity(options, limits).then((d) => live && (setCx(d), done()), fail);
    } else {
      api.codeLines(options).then((d) => live && (setLines(d), done()), fail);
    }
    return () => {
      live = false;
    };
  }, [view, range, allFiles, exclude, path, limits]);

  useEffect(() => {
    const id = setTimeout(() => setPath(pathInput.trim()), 400);
    return () => clearTimeout(id);
  }, [pathInput]);

  /** Save the edited rules and count again */
  const applyRules = () => {
    const next = rules(draft);
    if (next.join("\n") === exclude.join("\n")) return;
    setStatsExclude(repo, next);
  };

  /** Show a tooltip next to a mark (coordinates relative to the scrolling body) */
  const show = (e: React.MouseEvent | React.FocusEvent, lines: string[]) => {
    const b = box.current;
    if (!b) return;
    const r = (e.currentTarget as Element).getBoundingClientRect();
    const br = b.getBoundingClientRect();
    // At the pointer for the mouse (a column's hit area is taller than its bar), above the mark for the keyboard;
    // never above the visible part of the body
    const px = "clientX" in e ? e.clientX : r.left + r.width / 2;
    const py = "clientY" in e ? e.clientY - 4 : r.top;
    const x = Math.min(Math.max(px - br.left, 90), br.width - 90) + b.scrollLeft;
    setTip({ x, y: Math.max(py - br.top, 48) + b.scrollTop, lines });
  };
  const hide = () => setTip(null);

  return (
    <div className="modal-back" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal stats-win" role="dialog" aria-modal="true" aria-label={view === "lines" ? t("代码行数") : view === "complexity" ? t("函数复杂度") : t("贡献统计")} onKeyDown={(e) => e.key === "Escape" && onClose()}>
        <div className="stats-head">
          <span className="seg stats-views" role="radiogroup" aria-label={t("统计什么")}>
            <button type="button" role="radio" aria-checked={view === "contrib"} className={view === "contrib" ? "on" : ""} onClick={() => setView("contrib")}>
              {t("贡献统计")}
            </button>
            <button type="button" role="radio" aria-checked={view === "lines"} className={view === "lines" ? "on" : ""} onClick={() => setView("lines")}>
              {t("代码行数")}
            </button>
            <button type="button" role="radio" aria-checked={view === "complexity"} className={view === "complexity" ? "on" : ""} onClick={() => setView("complexity")}>
              {t("函数复杂度")}
            </button>
          </span>
          {view === "contrib" && <span className="dim small mono">{branch}</span>}
          <span className="grow" />
          <span className="stats-path">
            <input
              value={pathInput}
              placeholder={t("整个仓库")}
              aria-label={t("只统计这个文件夹或文件")}
              title={t("只统计这个文件夹或文件（从仓库根目录写起，比如 src/ 或 README.md）")}
              spellCheck={false}
              onChange={(e) => setPathInput(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && setPath(pathInput.trim())}
            />
            {pathInput && (
              <button type="button" className="ib" title={t("统计整个仓库")} aria-label={t("统计整个仓库")} onClick={() => (setPathInput(""), setPath(""))}>
                ×
              </button>
            )}
          </span>
          {view === "contrib" && (
            <span className="seg" role="radiogroup" aria-label={t("时间范围")}>
              {RANGES.map((r) => (
                <button key={r.k} type="button" role="radio" aria-checked={range === r.k} className={range === r.k ? "on" : ""} onClick={() => setStatsRange(r.k)}>
                  {r.label()}
                </button>
              ))}
            </span>
          )}
          <button type="button" className="ib" title={t("关闭（Esc）")} aria-label={t("关闭")} onClick={onClose} autoFocus>
            ×
          </button>
        </div>
        <div className="stats-body" ref={box} onScroll={hide} aria-busy={loading}>
          {error && <p className="err">{tr(error)}</p>}
          {!(view === "contrib" ? data : view === "complexity" ? cx : lines) && !error && <p className="dim">{t("正在统计…")}</p>}
          {view === "complexity" && cx && (
            <div className={loading ? "stats-stale" : ""}>
              <Functions data={cx} limits={limits} path={path} onOpen={onOpenFile} />
              <Limits limits={limits} />
              <p className="dim small stats-note">
                {t("按语法规则估算，支持 C、C++、C#、Java、JavaScript、TypeScript、Go、Rust、Kotlin、Swift、PHP、Dart 和 Python。圈复杂度从 1 起，每个 if、循环、case、catch、&&、||、三元运算各加 1；行数只算代码行，不含空行和注释；匿名的回调函数算在外层函数里。")}
                {cx.other_files > 0 && " " + t("另有 {0} 个文件不是支持的语言，没算。", num(cx.other_files))}
              </p>
              <Generated
                label={t("包括自动生成的文件")}
                skipped={!allFiles && cx.skipped_files > 0 ? t("这次没算 {0} 个文件", num(cx.skipped_files)) : null}
                {...{ allFiles, setAllFiles: setStatsAllFiles, rulesOpen, setRulesOpen, exclude, draft, setDraft, applyRules }}
              />
            </div>
          )}
          {view === "lines" && lines && (
            <div className={loading ? "stats-stale" : ""}>
              <Languages data={lines} path={path} />
              <p className="dim small stats-note">
                {t("统计工作区里受 Git 管理的文件（未跟踪的文件不算）；嵌在别的文件里的代码算在所在文件的语言下，比如 HTML 里的 JavaScript 算 HTML。")}
                {lines.other_files > 0 && " " + t("另有 {0} 个文件不是能识别的语言（图片、数据等）或超过 8 MB，没算。", num(lines.other_files))}
              </p>
              <Generated
                label={t("包括自动生成的文件")}
                skipped={!allFiles && lines.skipped_files > 0 ? t("这次没算 {0} 个文件", num(lines.skipped_files)) : null}
                {...{ allFiles, setAllFiles: setStatsAllFiles, rulesOpen, setRulesOpen, exclude, draft, setDraft, applyRules }}
              />
            </div>
          )}
          {view === "contrib" && data && (
            <div className={loading ? "stats-stale" : ""}>
              <div className="stats-tiles">
                <Tile label={t("提交")} value={num(data.commits)} />
                <Tile label={t("作者")} value={num(data.authors.length)} />
                <Tile label={t("新增行")} value={data.no_lines ? "—" : data.added ? "+" + num(data.added) : "0"} />
                <Tile label={t("删除行")} value={data.no_lines ? "—" : data.deleted ? "−" + num(data.deleted) : "0"} />
              </div>
              {data.no_lines && <p className="dim small">{t("部分克隆的仓库里文件内容没有全部下载，不统计改动行数")}</p>}
              {!data.commits ? (
                <p className="dim stats-empty">{path ? t("这段时间当前分支上没有改过 {0} 的提交", path) : t("这段时间当前分支上没有提交")}</p>
              ) : (
                <>
                  <h3>{t("每月提交数")}</h3>
                  <Months data={data} show={show} hide={hide} />
                  <h3>{t("什么时候提交")}</h3>
                  <Heat heat={data.heat} show={show} hide={hide} />
                  <h3>{t("作者")}</h3>
                  <Authors data={data} onAuthor={onAuthor} />
                </>
              )}
              <p className="dim small stats-note">{t("只算当前分支的历史，不含合并提交；作者按 .mailmap 合并；时间按作者自己的时区。")}</p>
              {!data.no_lines && (
                <Generated
                  label={t("改动行数包括自动生成的文件")}
                  skipped={!allFiles && data.skipped > 0 ? t("这次没算 {0} 行", num(data.skipped)) : null}
                  {...{ allFiles, setAllFiles: setStatsAllFiles, rulesOpen, setRulesOpen, exclude, draft, setDraft, applyRules }}
                />
              )}
            </div>
          )}
          {tip && (
            <div className="stats-tip" role="tooltip" style={{ left: tip.x, top: tip.y }}>
              {tip.lines.map((l, i) => (
                <div key={i} className={i ? "dim" : ""}>
                  {l}
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

/** Whether generated files count, and the person's own rules for what's generated */
function Generated({
  label,
  skipped,
  allFiles,
  setAllFiles,
  rulesOpen,
  setRulesOpen,
  exclude,
  draft,
  setDraft,
  applyRules,
}: {
  label: string;
  skipped: string | null;
  allFiles: boolean;
  setAllFiles: (v: boolean) => void;
  rulesOpen: boolean;
  setRulesOpen: React.Dispatch<React.SetStateAction<boolean>>;
  exclude: string[];
  draft: string;
  setDraft: (v: string) => void;
  applyRules: () => void;
}) {
  return (
    <>

    <div className="dim small stats-note stats-lines">
      <label className="check">
        <input type="checkbox" checked={allFiles} onChange={(e) => setAllFiles(e.target.checked)} />
        {label}
      </label>
      {skipped && <span>· {skipped}</span>}
      <button type="button" className="linklike stats-rules-toggle" aria-expanded={rulesOpen} onClick={() => setRulesOpen((o) => !o)}>
        {exclude.length ? t("哪些算自动生成（另有 {0} 条自己的规则）", exclude.length) : t("哪些算自动生成…")}
      </button>
    </div>
    {rulesOpen && (
      <div className="stats-rules">
        <p className="dim small">
          {t("默认不计行数的：锁文件（pnpm-lock.yaml、Cargo.lock、go.sum 等）、压缩过的文件（*.min.js、*.min.css），以及仓库的 .gitattributes 里标了 linguist-generated 的文件（写 -linguist-generated 则照算）。")}
        </p>
        <label className="small" htmlFor="stats-rules">
          {t("再加上这些（每行一条，写法同 .gitattributes，比如 *.snap、vendor/**；只对这个仓库有效）：")}
        </label>
        <textarea
          id="stats-rules"
          className="mono"
          rows={4}
          spellCheck={false}
          value={draft}
          placeholder={"*.snap\nvendor/**"}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={applyRules}
        />
        <div className="stats-rules-foot">
          <span className="dim small">{t("离开输入框后生效")}</span>
          <button type="button" className="btn" disabled={rules(draft).join("\n") === exclude.join("\n")} onClick={applyRules}>
            {t("应用")}
          </button>
        </div>
      </div>
    )}
    </>
  );
}

/** Lines by language: totals, then a table with a bar for each language's share of all lines */
function Languages({ data, path }: { data: CodeLines; path: string }) {
  const [all, setAll] = useState(false);
  const total = data.total;
  const lines = (l: { code: number; comments: number; blanks: number }) => l.code + l.comments + l.blanks;
  const sum = lines(total);
  const pct = (n: number) => (sum ? (n / sum) * 100 : 0).toFixed(1) + "%";
  const max = Math.max(1, ...data.languages.map(lines));
  const list = all ? data.languages : data.languages.slice(0, 25);
  if (!data.languages.length) return <p className="dim stats-empty">{path ? t("{0} 里没有能识别语言的文件", path) : t("仓库里没有能识别语言的文件")}</p>;
  return (
    <>
      <div className="stats-tiles">
        <Tile label={t("总行数")} value={num(sum)} sub={t("{0} 个文件 · {1} 种语言", num(total.files), data.languages.length)} />
        <Tile label={t("代码行")} value={num(total.code)} sub={pct(total.code)} />
        <Tile label={t("注释行")} value={num(total.comments)} sub={pct(total.comments)} />
        <Tile label={t("空行")} value={num(total.blanks)} sub={pct(total.blanks)} />
      </div>
      <h3>{t("各语言")}</h3>
      <table className="stats-authors stats-langs">
        <thead>
          <tr>
            <th>{t("语言")}</th>
            <th className="num">{t("文件数")}</th>
            <th className="num">{t("代码")}</th>
            <th className="num">{t("注释")}</th>
            <th className="num">{t("空行")}</th>
            <th className="num">{t("合计")}</th>
          </tr>
        </thead>
        <tbody>
          {list.map((l) => (
            <tr key={l.name}>
              <td>{l.name}</td>
              <td className="num mono">{num(l.files)}</td>
              <td className="num mono">{num(l.code)}</td>
              <td className="num mono">{num(l.comments)}</td>
              <td className="num mono">{num(l.blanks)}</td>
              <td className="num stats-share">
                <span className="stats-bar" style={{ width: `${(lines(l) / max) * 100}%` }} aria-hidden="true" />
                <span className="mono">{num(lines(l))}</span>
                <span className="dim small"> {pct(lines(l))}</span>
              </td>
            </tr>
          ))}
          {!all && data.languages.length > 25 && (
            <tr>
              <td colSpan={6}>
                <button type="button" className="btn sm" onClick={() => setAll(true)}>
                  {t("显示全部 {0} 种语言", data.languages.length)}
                </button>
              </td>
            </tr>
          )}
        </tbody>
        <tfoot>
          <tr>
            <td>{t("合计")}</td>
            <td className="num mono">{num(total.files)}</td>
            <td className="num mono">{num(total.code)}</td>
            <td className="num mono">{num(total.comments)}</td>
            <td className="num mono">{num(total.blanks)}</td>
            <td className="num mono">{num(sum)}</td>
          </tr>
        </tfoot>
      </table>
    </>
  );
}

type SortKey = "complexity" | "lines" | "params";
const SHOWN = 100;

/** Function complexity: totals against the limits, the functions over them, and a summary per language */
function Functions({ data, limits, path, onOpen }: { data: Complexity; limits: ComplexityLimits; path: string; onOpen: (path: string, line: number) => void }) {
  const [sort, setSort] = useState<SortKey>("complexity");
  const [all, setAll] = useState(false);
  const avg = (sum: number, n: number) => (n ? (sum / n).toFixed(1) : "—");
  const rows = useMemo(() => {
    const order: SortKey[] = [sort, ...(["complexity", "lines", "params"] as SortKey[]).filter((k) => k !== sort)];
    return [...data.flagged].sort((a, b) => {
      for (const k of order) if (a[k] !== b[k]) return b[k] - a[k];
      return a.path.localeCompare(b.path) || a.line - b.line;
    });
  }, [data.flagged, sort]);
  if (!data.functions) {
    return <p className="dim stats-empty">{path ? t("{0} 里没有找到函数", path) : t("仓库里没有找到函数")}</p>;
  }
  const list = all ? rows : rows.slice(0, SHOWN);
  const over = (f: FunctionInfo, k: SortKey) => f[k] > limits[k];
  const head = (k: SortKey, label: string) => (
    <th className="num" aria-sort={sort === k ? "descending" : "none"}>
      <button type="button" className="linklike" onClick={() => setSort(k)}>
        {label}
        {sort === k ? " ↓" : ""}
      </button>
    </th>
  );
  return (
    <>
      <div className="stats-tiles">
        <Tile label={t("函数")} value={num(data.functions)} sub={t("{0} 个文件 · 平均圈复杂度 {1}", num(data.files), avg(data.complexity_sum, data.functions))} />
        <Tile label={t("圈复杂度超过 {0}", limits.complexity)} value={num(data.over_complexity)} sub={t("最高 {0}", num(data.max_complexity))} />
        <Tile label={t("超过 {0} 行", limits.lines)} value={num(data.over_lines)} sub={t("最长 {0} 行", num(data.max_lines))} />
        <Tile label={t("参数超过 {0} 个", limits.params)} value={num(data.over_params)} sub={t("最多 {0} 个", num(data.max_params))} />
      </div>
      <h3>
        {t("超过上限的函数")}
        {data.flagged_total > 0 && <span className="dim small"> {num(data.flagged_total)}</span>}
      </h3>
      {!rows.length ? (
        <p className="dim">{t("没有超过上限的函数")}</p>
      ) : (
        <table className="stats-authors stats-langs stats-funcs">
          <thead>
            <tr>
              <th>{t("函数")}</th>
              <th>{t("位置")}</th>
              {head("complexity", t("圈复杂度"))}
              {head("lines", t("行数"))}
              {head("params", t("参数"))}
            </tr>
          </thead>
          <tbody>
            {list.map((f) => (
              <tr key={`${f.path}:${f.line}:${f.name}`}>
                <td>
                  <button type="button" className="linklike mono" title={t("打开 {0} 第 {1} 行", f.path, f.line)} onClick={() => onOpen(f.path, f.line)}>
                    {f.name}
                  </button>
                </td>
                <td className="dim mono stats-path-cell" title={`${f.path}:${f.line}`}>
                  {f.path}:{f.line}
                </td>
                {(["complexity", "lines", "params"] as SortKey[]).map((k) => (
                  <td key={k} className={"num mono" + (over(f, k) ? " stats-over" : "")}>
                    {num(f[k])}
                  </td>
                ))}
              </tr>
            ))}
            {!all && rows.length > SHOWN && (
              <tr>
                <td colSpan={5}>
                  <button type="button" className="btn sm" onClick={() => setAll(true)}>
                    {t("显示全部 {0} 个", num(rows.length))}
                  </button>
                </td>
              </tr>
            )}
          </tbody>
        </table>
      )}
      {data.flagged_total > data.flagged.length && <p className="dim small">{t("只列出最复杂的 {0} 个", num(data.flagged.length))}</p>}
      <h3>{t("各语言")}</h3>
      <table className="stats-authors stats-langs">
        <thead>
          <tr>
            <th>{t("语言")}</th>
            <th className="num">{t("文件数")}</th>
            <th className="num">{t("函数")}</th>
            <th className="num">{t("平均圈复杂度")}</th>
            <th className="num">{t("超过上限")}</th>
          </tr>
        </thead>
        <tbody>
          {data.languages.map((l) => (
            <tr key={l.name}>
              <td>{l.name}</td>
              <td className="num mono">{num(l.files)}</td>
              <td className="num mono">{num(l.functions)}</td>
              <td className="num mono">{avg(l.complexity_sum, l.functions)}</td>
              <td className={"num mono" + (l.over ? " stats-over" : "")}>{num(l.over)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </>
  );
}

/** The three limits, changed when a field is left or Enter is pressed; shared with the other windows */
function Limits({ limits }: { limits: ComplexityLimits }) {
  const fields: { k: SortKey; label: string }[] = [
    { k: "complexity", label: t("圈复杂度") },
    { k: "lines", label: t("函数行数") },
    { k: "params", label: t("参数个数") },
  ];
  const [text, setText] = useState<Record<SortKey, string>>(() => ({ complexity: String(limits.complexity), lines: String(limits.lines), params: String(limits.params) }));
  useEffect(() => setText({ complexity: String(limits.complexity), lines: String(limits.lines), params: String(limits.params) }), [limits]);
  const commit = (k: SortKey) => {
    const v = limitValue(text[k]);
    if (v === null) setText((x) => ({ ...x, [k]: String(limits[k]) }));
    else if (v !== limits[k]) setStatsLimits({ ...limits, [k]: v });
  };
  return (
    <div className="dim small stats-note stats-lines stats-limits">
      <span>{t("上限：")}</span>
      {fields.map(({ k, label }) => (
        <label key={k}>
          {label}{" "}
          <input
            type="number"
            min={1}
            max={100000}
            step={1}
            value={text[k]}
            onChange={(e) => setText((x) => ({ ...x, [k]: e.target.value }))}
            onBlur={() => commit(k)}
            onKeyDown={(e) => e.key === "Enter" && commit(k)}
          />
        </label>
      ))}
      <span>{t("超过的算超标（行数只算代码行）")}</span>
    </div>
  );
}

function Tile({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return (
    <div className="stats-tile">
      <div className="dim small">{label}</div>
      <div className="stats-num">{value}</div>
      {sub && <div className="dim small stats-sub">{sub}</div>}
    </div>
  );
}

type Show = (e: React.MouseEvent | React.FocusEvent, lines: string[]) => void;

/** Commits per month: bars on a shared baseline, a few recessive grid lines, labels every few months */
function Months({ data, show, hide }: { data: Contributions; show: Show; hide: () => void }) {
  const ms = data.months;
  const max = Math.max(1, ...ms.map((m) => m.commits));
  // Round the axis top to a "nice" number
  const step = niceStep(max / 3);
  const top = Math.ceil(max / step) * step;
  const W = 760;
  const H = 150;
  const left = 34;
  const bottom = 20;
  const ph = H - bottom - 6;
  const slot = (W - left) / Math.max(1, ms.length);
  const bw = Math.max(2, Math.min(28, slot - 2));
  const every = Math.ceil(ms.length / 12);
  return (
    <svg className="stats-chart" viewBox={`0 0 ${W} ${H}`} role="img" aria-label={t("每月提交数")}>
      {Array.from({ length: Math.round(top / step) + 1 }, (_, i) => {
        const v = i * step;
        const y = 6 + ph - (v / top) * ph;
        return (
          <g key={i}>
            <line x1={left} x2={W} y1={y} y2={y} className={i ? "grid" : "axis"} />
            <text x={left - 6} y={y + 3} textAnchor="end" className="tick">
              {v}
            </text>
          </g>
        );
      })}
      {ms.map((m, i) => {
        const h = (m.commits / top) * ph;
        const x = left + i * slot + (slot - bw) / 2;
        const label = [t("{0}：{1} 个提交", m.month, m.commits), ...(data.no_lines ? [] : [t("+{0} −{1} 行", num(m.added), num(m.deleted))])];
        return (
          <g key={m.month}>
            {m.commits > 0 && <path d={barPath(x, 6 + ph, bw, h)} className="bar" />}
            {/* The hit area is the whole column, taller than the bar */}
            <rect
              x={left + i * slot}
              y={0}
              width={slot}
              height={H - bottom}
              className="hit"
              tabIndex={0}
              aria-label={label.join("，")}
              onMouseEnter={(e) => show(e, label)}
              onFocus={(e) => show(e, label)}
              onMouseLeave={hide}
              onBlur={hide}
            />
            {i % every === 0 && (
              <text x={left + i * slot + slot / 2} y={H - 6} textAnchor="middle" className="tick">
                {m.month.slice(2).replace("-", "/")}
              </text>
            )}
          </g>
        );
      })}
    </svg>
  );
}

/** A bar with 4 px rounded top corners, square at the baseline */
function barPath(x: number, base: number, w: number, h: number) {
  const r = Math.min(4, w / 2, h);
  const y = base - h;
  return `M${x},${base}V${y + r}Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${base}Z`;
}

function niceStep(raw: number) {
  if (raw <= 1) return 1;
  const p = 10 ** Math.floor(Math.log10(raw));
  const f = raw / p;
  return (f <= 1 ? 1 : f <= 2 ? 2 : f <= 5 ? 5 : 10) * p;
}

/** Weekday × hour: cells darker with more commits (5 steps of the accent, empty cells only outlined) */
function Heat({ heat, show, hide }: { heat: number[][]; show: Show; hide: () => void }) {
  const max = Math.max(1, ...heat.flat());
  const days = WEEKDAYS();
  return (
    <div className="stats-heat" role="grid" aria-label={t("什么时候提交")}>
      <div className="heat-row heat-hours" role="row">
        <span />
        {Array.from({ length: 24 }, (_, h) => (
          <span key={h} className="tick" role="columnheader">
            {h % 3 === 0 ? h : ""}
          </span>
        ))}
      </div>
      {heat.map((row, d) => (
        <div key={d} className="heat-row" role="row">
          <span className="tick" role="rowheader">
            {days[d]}
          </span>
          {row.map((n, h) => {
            const step = n ? Math.min(5, Math.ceil((n / max) * 5)) : 0;
            const label = t("{0} {1}:00–{2}:00：{3} 个提交", days[d], h, h + 1, n);
            return (
              <span
                key={h}
                role="gridcell"
                tabIndex={0}
                className={"heat-cell s" + step}
                aria-label={label}
                onMouseEnter={(e) => show(e, [label])}
                onFocus={(e) => show(e, [label])}
                onMouseLeave={hide}
                onBlur={hide}
              />
            );
          })}
        </div>
      ))}
      <div className="heat-legend dim small">
        {t("少")}
        {[0, 1, 2, 3, 4, 5].map((s) => (
          <span key={s} className={"heat-cell s" + s} aria-hidden="true" />
        ))}
        {t("多")}
      </div>
    </div>
  );
}

function Authors({ data, onAuthor }: { data: Contributions; onAuthor: (a: AuthorStats) => void }) {
  const [all, setAll] = useState(false);
  const max = Math.max(1, ...data.authors.map((a) => a.commits));
  const list = useMemo(() => (all ? data.authors : data.authors.slice(0, 30)), [all, data.authors]);
  return (
    <table className="stats-authors">
      <thead>
        <tr>
          <th>{t("作者")}</th>
          <th className="num">{t("提交")}</th>
          {!data.no_lines && <th className="num">{t("新增 / 删除行")}</th>}
          <th>{t("期间")}</th>
        </tr>
      </thead>
      <tbody>
        {list.map((a) => (
          <tr key={a.name + a.email}>
            <td>
              <button type="button" className="stats-who" title={t("在日志里只看 {0} 的提交", a.name)} onClick={() => onAuthor(a)}>
                <Avatar name={a.name} email={a.email} />
                <span className="stats-name">{a.name}</span>
                <span className="dim small stats-mail">{a.email}</span>
              </button>
            </td>
            <td className="num">
              <span className="stats-bar" style={{ width: `${(a.commits / max) * 100}%` }} aria-hidden="true" />
              <span className="mono">{num(a.commits)}</span>
              <span className="dim small"> {Math.round((a.commits / data.commits) * 100)}%</span>
            </td>
            {!data.no_lines && (
              <td className="num mono">
                <span className="plus">+{num(a.added)}</span> <span className="minus">−{num(a.deleted)}</span>
              </td>
            )}
            <td className="dim small">
              {day(a.first)} – {day(a.last)}
            </td>
          </tr>
        ))}
        {!all && data.authors.length > 30 && (
          <tr>
            <td colSpan={4}>
              <button type="button" className="btn sm" onClick={() => setAll(true)}>
                {t("显示全部 {0} 位作者", data.authors.length)}
              </button>
            </td>
          </tr>
        )}
      </tbody>
    </table>
  );
}
