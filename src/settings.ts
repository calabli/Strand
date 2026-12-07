// App settings and recently opened repositories. Stored in the UI's local storage on this machine, per user, not per repository.
// The language is stored separately in i18n (switching it reloads the window).

import { useEffect, useState } from "react";

export type MarkdownMode = "inline" | "split" | "source";

/**
 * What a launch opens: every repository window that was open when Strand last quit, only the repository opened
 * last, or the welcome page ("Open a repository" with the recent list)
 */
export type Startup = "windows" | "last" | "welcome";

export interface Settings {
  /** Theme: follow system, light, dark (spec §3.5) */
  theme: "auto" | "light" | "dark";
  /** Auto-fetch when the window gains focus (spec §7.1) */
  autoFetch: boolean;
  /** Minimum interval between auto-fetches (minutes) */
  fetchMinutes: number;
  /** Add a sign-off line (Signed-off-by) at the end of the message when committing */
  signOff: boolean;
  /** Show exact dates in the log; relative times when off (spec §5.2) */
  exactDates: boolean;
  /** Combine a local branch and its remote branch into one label when on the same commit (display options in spec §5.1) */
  mergeRefs: boolean;
  /** Show merge commit titles in grey (display options in spec §5.1) */
  dimMerges: boolean;
  /** What a launch opens (when no repository is given on the command line) */
  startup: Startup;
  /** Check for a new version on startup */
  autoUpdate: boolean;
  /** Diff view: unified (top and bottom) or side by side (spec §10.1) */
  diffView: "unified" | "split";
  /** Ignore whitespace in diffs: display only */
  ignoreWs: boolean;
  /** Fold long unchanged stretches in diffs (off shows the whole file) */
  diffFold: boolean;
  /** Show blame in diffs (the date and author that last changed each line) */
  diffBlame: boolean;
  /** Show spaces and tabs as dots and arrows in diffs */
  diffWs: boolean;
  /** Show line numbers in diffs */
  diffLineNo: boolean;
  /** Wrap long lines in diffs (when off, the unified view scrolls horizontally and side by side truncates) */
  diffWrap: boolean;
  /** Syntax highlighting in diffs and full file text */
  diffSyntax: boolean;
  /** Indent guides in diffs and full file text */
  diffIndent: boolean;
  /** Show file lists as a directory tree (spec §4.7): shared by the commit panel and commit details */
  groupByDir: boolean;
  /** Widths set by dragging splitters (px): commit panel on the left, commit details on the right, branch tree on the log's left */
  paneLeft: number;
  paneRight: number;
  paneTree: number;
  /** Heights set by vertical dragging in commit details (px): file list, commit info (with the diff box shown); null is automatic */
  detailFiles: number | null;
  detailInfo: number | null;
  /** Width of the change chain column in the file view */
  paneHistory: number;
  /** Save edited files automatically (a second after typing stops, and when leaving the editor) */
  autoSave: boolean;
  /** Run the repository's Git hooks (pre-commit, commit-msg) when committing; off commits with --no-verify */
  runHooks: boolean;
  /** The preview last chosen per file extension ("text" for the plain text, a built-in kind, or "plugin:<id>") */
  previewChoice: Record<string, string>;
  markdownMode: MarkdownMode;
  markdownSyncScroll: boolean;
  /** Color (), [] and {} by nesting depth in code (diffs, file text, the editor) */
  rainbowBrackets: boolean;
  /** Zoom of the whole window (1 = 100%), see zoom.ts */
  zoom: number;
}

export const DEFAULTS: Settings = { theme: "auto", autoFetch: true, fetchMinutes: 5, signOff: false, exactDates: true, mergeRefs: true, dimMerges: true, startup: "windows", autoUpdate: true, diffView: "unified", ignoreWs: false, diffFold: true, diffBlame: false, diffWs: false, diffLineNo: true, diffWrap: true, diffSyntax: true, diffIndent: true, groupByDir: false, paneLeft: 280, paneRight: 340, paneTree: 220, detailFiles: null, detailInfo: null, paneHistory: 320, autoSave: true, runHooks: true, previewChoice: {}, markdownMode: "split", markdownSyncScroll: true, rainbowBrackets: true, zoom: 1 };

const KEY = "strand.settings";
const listeners = new Set<() => void>();

/** Settings from saved JSON text, filled in with the defaults */
function parse(text: string | null): Settings {
  try {
    const saved = JSON.parse(text ?? "{}");
    if (!saved || typeof saved !== "object" || Array.isArray(saved)) return { ...DEFAULTS };
    // Before 0.1.12 startup was one switch, reopenLast: on reopened every window, off showed the welcome page
    if ("reopenLast" in saved) {
      if (!("startup" in saved)) saved.startup = saved.reopenLast === false ? "welcome" : "windows";
      delete saved.reopenLast;
    }
    return { ...DEFAULTS, ...saved };
  } catch {
    return { ...DEFAULTS };
  }
}

function load(): Settings {
  try {
    return parse(localStorage.getItem(KEY));
  } catch {
    return { ...DEFAULTS };
  }
}

let current = load();

export const settings = (): Settings => current;

export function setSettings(patch: Partial<Settings>) {
  current = { ...current, ...patch };
  const json = JSON.stringify(current);
  try {
    localStorage.setItem(KEY, json);
  } catch {
    /* Can't save: valid for this session only */
  }
  void saveShared(json);
  applyTheme();
  listeners.forEach((f) => f());
}

/** Run `f` after every settings change (here or in another window); returns the unsubscribe function */
export function onSettings(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

// ---------- Sharing between windows ----------
// Every window is its own process, so the WebView's storage events never reach the others. The shell keeps a shared
// settings file: each change is written there, and a window reads it back when it gains focus or becomes visible, so
// switching to another window brings it up to date (theme, zoom and the rest re-apply through the listeners).

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
/** The shared JSON this window last wrote or took over, so reading it back again changes nothing */
let sharedSeen: string | null = null;

async function saveShared(json: string) {
  if (!inTauri) return;
  sharedSeen = json;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("settings_shared_set", { json });
  } catch {
    /* Other windows just won't see this change until they restart */
  }
}

/** Take over settings another window saved since this one last looked */
async function syncShared() {
  if (!inTauri) return;
  let text: string | null = null;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    text = await invoke<string | null>("settings_shared_get");
  } catch {
    return;
  }
  if (text === null) {
    // Nothing shared yet (first run of a version with sharing): start it from this window's settings
    void saveShared(JSON.stringify(current));
    return;
  }
  if (text === sharedSeen) return;
  sharedSeen = text;
  const next = parse(text);
  if (JSON.stringify(next) === JSON.stringify(current)) return;
  current = next;
  try {
    localStorage.setItem(KEY, JSON.stringify(current));
  } catch {
    /* Valid for this session only */
  }
  applyTheme();
  listeners.forEach((f) => f());
}

if (typeof window !== "undefined") {
  window.addEventListener("focus", () => void syncShared());
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") void syncShared();
  });
  void syncShared();
}

export function useSettings(): Settings {
  const [s, set] = useState(current);
  useEffect(() => {
    const f = () => set(current);
    listeners.add(f);
    return () => {
      listeners.delete(f);
    };
  }, []);
  return s;
}

/** Write the theme on the root element: removed for auto, leaving it to the system */
export function applyTheme() {
  if (typeof document === "undefined") return;
  const r = document.documentElement;
  if (current.theme === "auto") delete r.dataset.theme;
  else r.dataset.theme = current.theme;
  // Bracket colors are classes on every bracket; turning them off is one switch on the root
  if (current.rainbowBrackets) delete r.dataset.rainbow;
  else r.dataset.rainbow = "off";
}
applyTheme();

// ---------- Recently opened repositories ----------

export interface RecentRepo {
  path: string;
  name: string;
  /** Last opened time (Unix seconds) */
  opened: number;
  /** Pinned to the top of the list */
  pinned: boolean;
}

const REPOS = "strand.repos";
const MAX_REPOS = 30;
const repoListeners = new Set<() => void>();

function loadRepos(): RecentRepo[] {
  try {
    const v = JSON.parse(localStorage.getItem(REPOS) ?? "[]");
    return Array.isArray(v) ? v : [];
  } catch {
    return [];
  }
}

let repos = loadRepos();

function saveRepos(next: RecentRepo[]) {
  // Pinned first, the rest by most recently opened; at most 30 unpinned kept
  const pinned = next.filter((r) => r.pinned);
  const rest = next.filter((r) => !r.pinned).sort((a, b) => b.opened - a.opened).slice(0, MAX_REPOS);
  repos = [...pinned.sort((a, b) => a.name.localeCompare(b.name)), ...rest];
  try {
    localStorage.setItem(REPOS, JSON.stringify(repos));
  } catch {
    /* Only for this session */
  }
  repoListeners.forEach((f) => f());
}


/** Record it after opening successfully */
export function rememberRepo(path: string, name: string) {
  const old = repos.find((r) => r.path === path);
  saveRepos([...repos.filter((r) => r.path !== path), { path, name, opened: Math.floor(Date.now() / 1000), pinned: old?.pinned ?? false }]);
}

export function forgetRepo(path: string) {
  saveRepos(repos.filter((r) => r.path !== path));
}

export function togglePin(path: string) {
  saveRepos(repos.map((r) => (r.path === path ? { ...r, pinned: !r.pinned } : r)));
}

export function useRecentRepos(): RecentRepo[] {
  const [s, set] = useState(repos);
  useEffect(() => {
    const f = () => set(repos);
    repoListeners.add(f);
    return () => {
      repoListeners.delete(f);
    };
  }, []);
  return s;
}
