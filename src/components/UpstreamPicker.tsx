// Choosing the remote branch a local branch tracks, in a palette.

import { useState } from "react";
import { api, errOf } from "../api/commands";
import type { Branch, RefsList, RepoState } from "../api/types";
import { t } from "../i18n";
import { COMMIT_ICONS } from "./commitOps";
import { Palette } from "./Palette";

export function UpstreamPicker({ branch: b, remotes, done, setError, onClose }: { branch: Branch; remotes: RefsList["remotes"]; done: (st: RepoState, message: string) => void; setError: (message: string) => void; onClose: () => void }) {
  const [query, setQuery] = useState("");
  return (
    <Palette
      label={t("跟踪的远程分支")}
      placeholder={t("{0} 跟踪哪个远程分支", b.name)}
      query={query}
      onQuery={setQuery}
      empty={t("没有远程分支，先抓取一下")}
      onClose={onClose}
      rows={(() => {
        const q = query.trim().toLowerCase();
        const pick = (up: string | null) => {
          onClose();
          api.branchSetUpstream(b.name, up).then(
            (st) => done(st, up ? t("{0} 现在跟踪 {1}", b.name, up) : t("{0} 不再跟踪远程分支", b.name)),
            (e) => setError(errOf(e).message),
          );
        };
        const found = remotes.filter((r) => !r.name.endsWith("/HEAD") && (!q || r.name.toLowerCase().includes(q)));
        return [
          ...found.map((r) => ({ key: r.name, section: t("远程分支"), label: r.name, icon: COMMIT_ICONS.fetch, detail: r.name === b.upstream ? t("现在跟踪的") : "", run: () => pick(r.name) })),
          ...(b.upstream && (!q || t("不跟踪").includes(q)) ? [{ key: "\u0000none", section: t("其他"), label: t("不跟踪"), icon: COMMIT_ICONS.cancel, detail: t("取消跟踪 {0}", b.upstream), run: () => pick(null) }] : []),
        ];
      })()}
    />
  );
}
