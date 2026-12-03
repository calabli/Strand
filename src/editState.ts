// Worktree files with unsaved edits in an editor (file tabs or the diff's edit dialog), so closing a tab, switching
// repositories or closing the window can ask first. Keyed per editor instance so closing one editor never clears another's dirty state.

import { useEffect, useState } from "react";

const dirtyByOwner = new Map<symbol, string>();
const listeners = new Set<() => void>();
const notify = () => listeners.forEach((f) => f());

export function setDirty(path: string, on: boolean, owner?: symbol) {
  if (owner) {
    const prev = dirtyByOwner.get(owner);
    if (on) {
      if (prev === path) return;
      dirtyByOwner.set(owner, path);
    } else {
      if (prev === undefined) return;
      dirtyByOwner.delete(owner);
    }
    notify();
    return;
  }
  // Legacy / force-clear by path (e.g. after user confirms discarding edits for `path`)
  if (!on) {
    let changed = false;
    for (const [k, v] of dirtyByOwner) {
      if (v === path) {
        dirtyByOwner.delete(k);
        changed = true;
      }
    }
    if (changed) notify();
  }
}

export const dirtyPaths = () => [...new Set(dirtyByOwner.values())];
export const isDirty = (path: string) => {
  for (const v of dirtyByOwner.values()) if (v === path) return true;
  return false;
};

/** Re-render when the set changes; returns the paths with unsaved edits */
export function useDirty(): string[] {
  const [v, set] = useState(dirtyPaths);
  useEffect(() => {
    const f = () => set(dirtyPaths());
    listeners.add(f);
    return () => {
      listeners.delete(f);
    };
  }, []);
  return v;
}
