// What the diff tabs show: which two contents are compared, and for which file.

/** What the diff tab shows: a file in the worktree or a file in a commit */
export type DiffTarget =
  | { kind: "worktree"; path: string; directory?: string }
  | { kind: "commit"; id: string; path: string }
  | { kind: "compare"; from: string; to: string; path: string }
  /** A file in a shelf entry (spec §4.9) */
  | { kind: "shelf"; id: number; name: string; path: string }
  /** Any two contents compared (two files, a file and the clipboard); text null means a binary file (only images can be shown); file is the worktree path */
  | { kind: "texts"; path: string; left: TextSide; right: TextSide };
export type TextSide = { label: string; text: string | null; file?: string };

/** Identifies a diff tab: what is compared and which file */
export const diffKey = (d: DiffTarget) =>
  d.kind === "worktree" ? (d.directory ? `wd:${d.directory}` : `w:${d.path}`) : d.kind === "commit" ? `c:${d.id}:${d.path}` : d.kind === "compare" ? `p:${d.from}:${d.to}:${d.path}` : d.kind === "shelf" ? `s:${d.id}:${d.path}` : `x:${d.left.label}:${d.right.label}`;
