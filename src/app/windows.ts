// Which windows, dialogs and pop-ups are open in a repository, and what each one shows. components/AppWindows.tsx draws them.

import { useCallback, useEffect, useState } from "react";
import type { Branch, Commit, FileChange } from "../api/types";
import type { StatsView } from "../components/StatsWindow";
import { setPluginsOpener } from "../preview";

/** Windows about the open repository: they close when another one is opened */
const REPO_WINDOWS = {
  /** A patch as text; null while it's being made */
  patch: null as { title: string; text: string | null; name: string } | null,
  /** Apply patch: with a dragged-in patch, or opened empty */
  applying: null as { text: string; name?: string } | null,
  /** Choosing the files of a commit to cherry-pick or revert */
  pickFiles: null as { commit: Commit; files: FileChange[]; initial: string[]; revert: boolean } | null,
  /** Browsing the repository at a commit */
  treeOf: null as { id: string; title: string } | null,
  blame: null as { path: string; rev: string | null } | null,
  reflog: false,
  remotes: false,
  /** Clean up merged branches: the target branch */
  cleanInto: null as string | null,
  /** Create a pull request, with its default title and description */
  newPr: null as { title: string; body: string } | null,
  stats: null as StatsView | null,
  maintenance: false,
  hooks: false,
  sparse: false,
  /** Choosing the remote branch a local branch tracks */
  upstream: null as Branch | null,
};
const APP_WINDOWS = {
  plugins: false,
  branches: false,
  repos: null as { x: number; y: number } | null,
  worktree: null as { branch?: string } | null,
  clone: false,
  /** Settings, opened at a section or at the top */
  settings: null as { section?: "git" } | null,
  palette: false,
  /** The list of past notifications */
  history: false,
};
type Open = typeof REPO_WINDOWS & typeof APP_WINDOWS;

export function useWindows() {
  const [open, setOpen] = useState<Open>({ ...REPO_WINDOWS, ...APP_WINDOWS });
  /** Open windows (give what they show) or close them (null or false) */
  const show = useCallback((change: Partial<Open>) => setOpen((o) => ({ ...o, ...change })), []);
  const togglePalette = () => setOpen((o) => ({ ...o, palette: !o.palette }));
  const closeRepoWindows = useCallback(() => show(REPO_WINDOWS), [show]);
  /** Show a patch once it's made; `failed` gets the error when it can't be */
  const showPatch = (title: string, p: Promise<string>, name: string, failed: (e: unknown) => void) => {
    show({ patch: { title, text: null, name } });
    p.then(
      (text) => setOpen((o) => (o.patch?.title === title ? { ...o, patch: { ...o.patch, text } } : o)),
      (e) => {
        show({ patch: null });
        failed(e);
      },
    );
  };
  useEffect(() => {
    setPluginsOpener(() => show({ plugins: true }));
    return () => setPluginsOpener(null);
  }, [show]);
  return { ...open, show, showPatch, togglePalette, closeRepoWindows };
}
export type Windows = ReturnType<typeof useWindows>;
