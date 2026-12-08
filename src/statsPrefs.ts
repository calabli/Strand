// Statistics window preferences, shared with the other windows (shared.ts) like settings: the period of the
// contributions view, whether generated files count, and own patterns of generated files per repository.

import { useEffect, useState } from "react";
import { publish, share } from "./shared";

export type Range = "30" | "90" | "365" | "all";

const RANGE_KEY = "strand.statsRange";
const ALL_KEY = "strand.statsAllFiles";
/** Own patterns of files whose lines aren't counted, per repository: { [repository path]: patterns } */
const EXCLUDE_KEY = "strand.statsExclude";
const DEFAULTS: Record<string, string> = { [RANGE_KEY]: "365", [ALL_KEY]: "0", [EXCLUDE_KEY]: "{}" };

const listeners = new Set<() => void>();
const changed = () => listeners.forEach((f) => f());

function read(key: string): string {
  try {
    return localStorage.getItem(key) ?? DEFAULTS[key];
  } catch {
    return DEFAULTS[key];
  }
}

/** Store a value (in this window); false if it was already that */
function store(key: string, value: string): boolean {
  if (read(key) === value) return false;
  try {
    localStorage.setItem(key, value);
  } catch {
    /* Valid for this session only */
  }
  return true;
}

function set(key: string, value: string) {
  if (!store(key, value)) return;
  publish(key);
  changed();
}

for (const key of [RANGE_KEY, ALL_KEY, EXCLUDE_KEY]) share(key, () => read(key), (v) => store(key, v) && changed());

const RANGES: Range[] = ["30", "90", "365", "all"];

export const statsRange = (): Range => {
  const v = read(RANGE_KEY) as Range;
  return RANGES.includes(v) ? v : "365";
};
export const setStatsRange = (r: Range) => set(RANGE_KEY, r);

export const statsAllFiles = () => read(ALL_KEY) === "1";
export const setStatsAllFiles = (on: boolean) => set(ALL_KEY, on ? "1" : "0");

function allExcludes(): Record<string, unknown> {
  try {
    const v = JSON.parse(read(EXCLUDE_KEY));
    return v && typeof v === "object" && !Array.isArray(v) ? v : {};
  } catch {
    return {};
  }
}

export function statsExclude(repo: string): string[] {
  const v = allExcludes()[repo];
  return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
}

export function setStatsExclude(repo: string, patterns: string[]) {
  const all = allExcludes();
  if (patterns.length) all[repo] = patterns;
  else delete all[repo];
  set(EXCLUDE_KEY, JSON.stringify(all));
}

/** Re-render on any change of these preferences, here or in another window */
export function useStatsPrefs() {
  const [, bump] = useState(0);
  useEffect(() => {
    const f = () => bump((n) => n + 1);
    listeners.add(f);
    return () => {
      listeners.delete(f);
    };
  }, []);
}
