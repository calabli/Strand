// The conflict session: read while the repository is mid merge, rebase, etc.

import { useCallback, useEffect, useState } from "react";
import { api } from "../api/commands";
import type { MergeSession } from "../api/types";
import { msgOf, type Repository } from "./repository";

export function useConflictSession({ repo, logKey, setError }: Repository) {
  const [session, setSession] = useState<MergeSession | null>(null);
  // Hidden on "continue later"
  const [conflictHidden, setConflictHidden] = useState(false);
  // How many conflicts remain: reported by the conflict view and shown in the toolbar's "in progress" notice (spec §3.3)
  const [conflictLeft, setConflictLeft] = useState<number | null>(null);
  const [conflictCmd, setConflictCmd] = useState<{ kind: "list" | "auto"; n: number } | null>(null);
  const repoMode = repo?.state ?? "normal";
  const refreshSession = useCallback(() => {
    api.mergeSession().then(setSession, (e) => setError(msgOf(e)));
  }, [setError]);
  useEffect(() => {
    if (repoMode === "normal") {
      setSession(null);
      setConflictHidden(false);
    } else refreshSession();
  }, [repoMode, logKey, refreshSession]);

  return {
    session,
    /** The conflict view takes the place of the panes */
    active: !!session && !conflictHidden,
    left: conflictLeft,
    command: conflictCmd,
    setLeft: setConflictLeft,
    refresh: refreshSession,
    end: () => setSession(null),
    hide: () => setConflictHidden(true),
    /** Show the conflict view, and have it open its list or accept what doesn't conflict */
    resume: (kind?: "list" | "auto") => {
      setConflictHidden(false);
      if (kind) setConflictCmd({ kind, n: Date.now() });
    },
  };
}
export type ConflictSession = ReturnType<typeof useConflictSession>;
