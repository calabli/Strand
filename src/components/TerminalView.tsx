// Built-in terminal: the user's shell (zsh, bash, PowerShell…) in pseudo terminals, started in the repository folder.
// - Several terminals as tabs; + opens another, ⌘W (Ctrl+Shift+W on Windows and Linux) or the × closes one, asking first
//   when a program is running in it. Switching away keeps them running.
// - When a shell ends, the pane says so and Enter starts a new one in its place.
// - Keys typed in the terminal go to the shell: on Windows and Linux Ctrl combos aren't taken by Strand's shortcuts
//   (Ctrl+C with a selection copies, Ctrl+V and Ctrl+Shift+V paste); on macOS ⌘ shortcuts stay Strand's.
// - Colors follow the light and dark theme; links in the output open in the browser.

import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import { Terminal, type ITheme } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import "@xterm/xterm/css/xterm.css";
import { api, openUrl } from "../api/commands";
import { t } from "../i18n";
import { matches } from "../keymap";
import { COMMIT_ICONS as I } from "./commitOps";
import { MenuIcon } from "./Menu";

const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

/** Report shown output after this many bytes, so each small piece doesn't cost a call */
const ACK_BYTES = 32 * 1024;

/** What App can ask of the terminal panel */
export type TerminalHandle = {
  /** Close the terminal shown; false when there was none */
  closeActive: () => boolean;
};

type Tab = { key: number; title: string | null };

const PLUS = "M7 2.5v9M2.5 7h9";
const CLOSE = "M3.5 3.5l7 7M10.5 3.5l-7 7";

export const TerminalView = forwardRef<
  TerminalHandle,
  {
    visible: boolean;
    onExternal: () => void;
    /** Ask before ending the programs running in a terminal being closed; resolves true to go ahead */
    confirmEnd: (names: string[]) => Promise<boolean>;
  }
>(function TerminalView({ visible, onExternal, confirmEnd }, ref) {
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [active, setActive] = useState<number | null>(null);
  const next = useRef(0);
  const panes = useRef(new Map<number, PaneHandle>());

  const add = () => {
    const key = ++next.current;
    setTabs((ts) => [...ts, { key, title: null }]);
    setActive(key);
  };
  const tabsRef = useRef(tabs);
  tabsRef.current = tabs;
  const remove = (key: number) => {
    const ts = tabsRef.current;
    const i = ts.findIndex((x) => x.key === key);
    if (i < 0) return;
    const rest = ts.filter((x) => x.key !== key);
    tabsRef.current = rest;
    setTabs(rest);
    setActive((a) => (a === key ? (rest[Math.min(i, rest.length - 1)]?.key ?? null) : a));
  };
  /** Close a terminal, asking first when its shell is running a program */
  const close = async (key: number) => {
    const id = panes.current.get(key)?.id();
    if (id != null) {
      const busy = await api.termBusy().catch(() => []);
      const mine = busy.filter((b) => b.id === id);
      if (mine.length && !(await confirmEnd(mine.map((b) => b.name)))) return;
    }
    remove(key);
  };
  const activeRef = useRef(active);
  activeRef.current = active;
  useImperativeHandle(ref, () => ({
    closeActive: () => {
      if (activeRef.current === null) return false;
      void close(activeRef.current);
      return true;
    },
  }));

  // The first time the panel shows, start a terminal
  const started = useRef(false);
  useEffect(() => {
    if (visible && !started.current) {
      started.current = true;
      add();
    }
  }, [visible]);

  const label = (x: Tab, i: number) => x.title || t("终端 {0}", i + 1);

  return (
    <div className="tabpanel terminal" hidden={!visible}>
      <div className="console-bar term-bar">
        <div className="term-tabs" role="tablist" aria-label={t("终端")}>
          {tabs.map((x, i) => (
            <div key={x.key} className={"term-tab" + (x.key === active ? " on" : "")} role="tab" aria-selected={x.key === active}>
              <button type="button" className="term-tab-name" title={label(x, i)} onClick={() => setActive(x.key)}>
                {label(x, i)}
              </button>
              <button type="button" className="ib term-tab-x" title={t("关闭终端")} aria-label={t("关闭终端")} onClick={() => void close(x.key)}>
                <MenuIcon d={CLOSE} />
              </button>
            </div>
          ))}
          <button type="button" className="ib" title={t("新建终端")} aria-label={t("新建终端")} onClick={add}>
            <MenuIcon d={PLUS} />
          </button>
        </div>
        <span className="grow" />
        <button type="button" className="ib" title={t("清屏")} aria-label={t("清屏")} disabled={active === null} onClick={() => active !== null && panes.current.get(active)?.clear()}>
          <MenuIcon d={I.drop} />
        </button>
        <button type="button" className="ib" title={t("在外部终端中打开")} aria-label={t("在外部终端中打开")} onClick={onExternal}>
          <MenuIcon d={I.web} />
        </button>
      </div>
      {tabs.length === 0 && (
        <div className="term-empty">
          <p className="dim">{t("没有打开的终端")}</p>
          <button type="button" className="btn" onClick={add}>
            {t("新建终端")}
          </button>
        </div>
      )}
      {tabs.map((x) => (
        <Pane
          key={x.key}
          shown={visible && x.key === active}
          ref={(h) => {
            if (h) panes.current.set(x.key, h);
            else panes.current.delete(x.key);
          }}
          onTitle={(title) => setTabs((ts) => ts.map((y) => (y.key === x.key ? { ...y, title } : y)))}
          onCloseKey={() => void close(x.key)}
        />
      ))}
    </div>
  );
});

type PaneHandle = {
  clear: () => void;
  /** The running shell's id (null while starting or after it ended) */
  id: () => number | null;
};

/** Read a theme variable */
const cssVar = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

/** Whether a #rrggbb color is dark */
const isDark = (hex: string) => {
  const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})/i.exec(hex);
  if (!m) return false;
  const [r, g, b] = m.slice(1).map((h) => parseInt(h, 16));
  return 0.299 * r + 0.587 * g + 0.114 * b < 128;
};

/** Terminal colors from the theme; the 16 ANSI colors are tuned to read well on the light or dark background */
function theme(): ITheme {
  const bg = cssVar("--win") || "#ffffff";
  const dark = isDark(bg);
  const ansi = dark
    ? {
        black: "#1E1F22", red: "#F75464", green: "#5FB865", yellow: "#E0B450", blue: "#548AF7", magenta: "#C77DBB", cyan: "#2AACB8", white: "#BCBEC4",
        brightBlack: "#6F737A", brightRed: "#FF7B85", brightGreen: "#7FD382", brightYellow: "#F2CB6B", brightBlue: "#7BA6FF", brightMagenta: "#DE9AD3", brightCyan: "#4FC9D4", brightWhite: "#DFE1E5",
      }
    : {
        black: "#1E1F22", red: "#C93636", green: "#1C7C3A", yellow: "#8A6100", blue: "#2457C5", magenta: "#9A3A9A", cyan: "#0B7A8A", white: "#C9CCD6",
        brightBlack: "#656976", brightRed: "#E05555", brightGreen: "#2E9A4E", brightYellow: "#A87700", brightBlue: "#3574F0", brightMagenta: "#B44FB4", brightCyan: "#1495A6", brightWhite: "#FFFFFF",
      };
  return {
    background: bg,
    foreground: cssVar("--fg") || "#1E1F22",
    cursor: cssVar("--accent") || "#3574F0",
    cursorAccent: bg,
    selectionBackground: cssVar("--sel-bg") || "#D4E2FF",
    ...ansi,
  };
}

const Pane = forwardRef<PaneHandle, { shown: boolean; onTitle: (title: string | null) => void; onCloseKey: () => void }>(function Pane({ shown, onTitle, onCloseKey }, ref) {
  const box = useRef<HTMLDivElement>(null);
  const term = useRef<Terminal | null>(null);
  const fit = useRef<FitAddon | null>(null);
  /** The running shell's id; null while starting or after it ended */
  const id = useRef<number | null>(null);
  const ended = useRef(false);
  const onTitleRef = useRef(onTitle);
  onTitleRef.current = onTitle;
  const onCloseKeyRef = useRef(onCloseKey);
  onCloseKeyRef.current = onCloseKey;

  useImperativeHandle(ref, () => ({ clear: () => term.current?.clear(), id: () => id.current }));

  useEffect(() => {
    const el = box.current!;
    const x = new Terminal({
      fontFamily: cssVar("--mono") || "monospace",
      fontSize: 12,
      lineHeight: 1.2,
      cursorBlink: true,
      scrollback: 5000,
      theme: theme(),
      allowProposedApi: false,
      macOptionIsMeta: false,
      // Shells don't send \r\n for a bare newline in some programs' output
      convertEol: false,
    });
    const f = new FitAddon();
    x.loadAddon(f);
    x.loadAddon(new WebLinksAddon((_e, uri) => void openUrl(uri)));
    x.open(el);
    term.current = x;
    fit.current = f;
    let alive = true;

    const start = () => {
      ended.current = false;
      id.current = null;
      try {
        f.fit();
      } catch {
        /* Hidden: use the default size until shown */
      }
      // Output shown but not reported yet; reported to this shell only, even if another one has started since
      let shell: number | null = null;
      let shown = 0;
      const ack = (size: number) => {
        shown += size;
        if (shell === null || shown < ACK_BYTES) return;
        void api.termAck(shell, shown).catch(() => {});
        shown = 0;
      };
      api
        .termOpen(x.cols, x.rows, (e) => {
          if (!alive) return;
          if (e.kind === "data") x.write(e.data, () => ack(e.size));
          else {
            id.current = null;
            ended.current = true;
            onTitleRef.current(null);
            x.write("\r\n\x1b[2m" + (e.code === null ? t("[进程已结束，按回车重新开始]") : t("[进程已结束，退出码 {0}，按回车重新开始]", e.code)) + "\x1b[0m\r\n");
          }
        })
        .then(
          (n) => {
            if (!alive) return void api.termClose(n);
            if (ended.current) return;
            id.current = n;
            shell = n;
            ack(0);
            // The panel may have changed size while the shell was starting (resizes then had nowhere to go)
            void api.termResize(n, x.cols, x.rows).catch(() => {});
          },
          (err: unknown) => {
            if (!alive) return;
            ended.current = true;
            const msg = err && typeof err === "object" && "message" in err ? String((err as { message: unknown }).message) : String(err);
            x.write("\x1b[31m" + msg + "\x1b[0m\r\n\x1b[2m" + t("[按回车重试]") + "\x1b[0m\r\n");
          },
        );
    };

    x.onData((d) => {
      if (ended.current) {
        if (d === "\r") start();
        return;
      }
      if (id.current !== null) void api.termWrite(id.current, d).catch(() => {});
    });
    x.onResize(({ cols, rows }) => {
      if (id.current !== null) void api.termResize(id.current, cols, rows).catch(() => {});
    });
    x.onTitleChange((title) => onTitleRef.current(title.trim() || null));

    // Copy and paste the way terminals on each system do
    x.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      // Strand's shortcut that closes the panel: xterm would send the key to the shell and keep it from Strand
      if (matches(e, "terminal")) return false;
      if (!isMac && e.ctrlKey && !e.altKey && !e.metaKey) {
        const k = e.key.toLowerCase();
        // Ctrl+W is the shell's (delete a word): Ctrl+Shift+W closes the terminal, as in Windows Terminal
        if (k === "w" && e.shiftKey) {
          e.preventDefault();
          onCloseKeyRef.current();
          return false;
        }
        if (k === "c" && (e.shiftKey || x.hasSelection())) {
          if (x.hasSelection()) void navigator.clipboard.writeText(x.getSelection()).catch(() => {});
          x.clearSelection();
          e.preventDefault();
          return false;
        }
        // Leave it to the browser's paste, which xterm turns into typed text
        if (k === "v") return false;
      }
      return true;
    });
    // Keys typed in the terminal belong to the shell: keep Strand's Ctrl shortcuts (Windows, Linux) from taking them
    const keep = (e: KeyboardEvent) => {
      if (!isMac && e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey && e.key !== "," && !matches(e, "terminal")) e.stopPropagation();
    };
    el.addEventListener("keydown", keep);

    // Follow the panel's size (only while shown: a hidden pane measures zero)
    let timer = 0;
    const ro = new ResizeObserver(() => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (el.clientWidth > 0 && el.clientHeight > 0) {
          try {
            f.fit();
          } catch {
            /* Not laid out yet */
          }
        }
      }, 30);
    });
    ro.observe(el);

    // Follow the light and dark theme
    const retheme = () => {
      x.options.theme = theme();
    };
    const mo = new MutationObserver(retheme);
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "style", "class"] });
    const mq = matchMedia("(prefers-color-scheme: dark)");
    mq.addEventListener("change", retheme);

    // The terminal font may arrive after the first measurement: measure again once it has
    void document.fonts?.ready.then(() => {
      if (!alive || el.clientWidth === 0) return;
      try {
        f.fit();
      } catch {
        /* Not laid out yet */
      }
    });

    start();
    return () => {
      alive = false;
      window.clearTimeout(timer);
      ro.disconnect();
      mo.disconnect();
      mq.removeEventListener("change", retheme);
      el.removeEventListener("keydown", keep);
      if (id.current !== null) void api.termClose(id.current);
      x.dispose();
      term.current = null;
    };
  }, []);

  // Fit and focus when shown
  useEffect(() => {
    if (!shown) return;
    const tm = window.setTimeout(() => {
      try {
        fit.current?.fit();
      } catch {
        /* Not laid out yet */
      }
      term.current?.focus();
    }, 0);
    return () => window.clearTimeout(tm);
  }, [shown]);

  return <div className="term-pane" ref={box} hidden={!shown} />;
});
