// What shows before a repository is open: checking Git, Git missing or too old, and the welcome page.

import type { GitInfo } from "../api/types";
import { t, tr } from "../i18n";
import { useRecentRepos } from "../settings";
import { RepoList } from "./RepoAndSettings";

export function StartScreen({
  git,
  booting,
  busy,
  error,
  trust,
  onTrust,
  onChoose,
  onClone,
  onOpen,
}: {
  /** null while Git is being checked */
  git: GitInfo | null;
  /** The repository chosen by the startup setting is still opening */
  booting: boolean;
  busy: boolean;
  error: string | null;
  /** A folder Git refused to open because another user owns it */
  trust: string | null;
  onTrust: (path: string) => void;
  onChoose: () => void;
  onClone: () => void;
  onOpen: (path: string) => void;
}) {
  const recent = useRecentRepos();
  // Until Git is checked and the startup repository has opened (or failed to), a quiet screen: showing the welcome page
  // meanwhile would flash it before the repository appears. The text only fades in when it takes a while.
  if (!git || (booting && git.ok)) {
    return (
      <div className="center">
        <span className="dim boot-msg">{git ? t("正在打开仓库…") : t("正在检测 Git…")}</span>
      </div>
    );
  }

  if (!git.ok) {
    return (
      <div className="center">
        <div className="card">
          <h1>{git.found ? t("Git 版本过低") : t("没有找到 Git")}</h1>
          <p>
            {t("Strand 需要系统里安装 Git {0} 或更高版本", git.min_version)}
            {git.found && git.version ? t("，当前是 {0}", git.version) : ""}
            {t("。")}
          </p>
          <p className="dim">{t("安装后重新打开 Strand。下载地址：git-scm.com/downloads")}</p>
        </div>
      </div>
    );
  }

  return (
      <div className="center">
        <div className="card">
          <h1>{t("打开一个仓库")}</h1>
          <p className="dim">{t("选择一个 Git 仓库所在的文件夹。")}</p>
          {error && <p className="err">{tr(error)}</p>}
          {trust && !busy && (
            <div className="welcome-btns">
              <button type="button" className="btn" onClick={() => onTrust(trust)}>
                {t("信任并打开")}
              </button>
            </div>
          )}
          <div className="welcome-btns">
            <button type="button" className="primary" onClick={onChoose} disabled={busy}>
              {busy ? t("正在读取…") : t("选择文件夹")}
            </button>
            <button type="button" className="btn" onClick={onClone} disabled={busy}>
              {t("克隆仓库…")}
            </button>
          </div>
          {recent.length > 0 && (
            <>
              <div className="dim small welcome-sec">{t("最近打开")}</div>
              <RepoList current={null} onOpen={onOpen} autoFocus={false} />
            </>
          )}
        </div>
      </div>
  );
}
