// Preferences every window shares: settings, language, shortcuts and the statistics options. Every window is its own process, so the WebView's
// storage events never reach the others. The shell keeps a shared file that mirrors these storage keys: a change is
// written there (shortly after, so dragging a splitter doesn't write on every pixel), and the shell tells every window
// when the file changes; a window also checks when it gains focus or becomes visible, and once at start.

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
const WRITE_MS = 150;

interface Entry {
  /** This window's value now, as stored */
  current: () => string;
  /** Take another window's value (store it and re-apply, without sharing it again) */
  apply: (v: string) => void;
  /** A write is waiting or in flight: don't take the file's (older) value meanwhile */
  busy: number;
  /** The shared value this window last wrote or took (its own copy may be stored differently, e.g. with new defaults) */
  seen?: string;
  timer?: ReturnType<typeof setTimeout>;
}

const entries = new Map<string, Entry>();

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const core = await import("@tauri-apps/api/core");
  return core.invoke<T>(cmd, args);
}

/** Share a storage key between windows; checks the shared file right away */
export function share(key: string, current: () => string, apply: (v: string) => void) {
  if (!inTauri) return;
  entries.set(key, { current, apply, busy: 0 });
  soon();
}

/** This window changed a shared key's value */
export function publish(key: string) {
  const e = entries.get(key);
  if (!e) return;
  if (!e.timer) e.busy++;
  clearTimeout(e.timer);
  e.timer = setTimeout(() => {
    e.timer = undefined;
    const value = e.current();
    const before = e.seen;
    e.seen = value;
    invoke("settings_shared_set", { key, value })
      .catch(() => {
        // The file still has the older value: don't take it for another window's change. Other windows just won't see
        // this one until the next
        e.seen = before ?? value;
      })
      .finally(() => e.busy--);
  }, WRITE_MS);
}

let running: Promise<void> | null = null;
let again = false;

/** Take over what other windows saved; one check at a time, one more if asked meanwhile */
function soon() {
  if (running) {
    again = true;
    return;
  }
  running = sync().finally(() => {
    running = null;
    if (again) {
      again = false;
      soon();
    }
  });
}

async function sync() {
  let map: Record<string, string> | null;
  try {
    map = await invoke<Record<string, string> | null>("settings_shared_get");
  } catch {
    return;
  }
  for (const [key, e] of entries) {
    if (e.busy) continue;
    const v = map?.[key];
    if (v === undefined) publish(key); // Nobody shared it yet: start from this window's value
    else {
      const news = v !== e.seen && v !== e.current();
      e.seen = v;
      if (news) e.apply(v);
    }
  }
}

if (inTauri) {
  window.addEventListener("focus", soon);
  document.addEventListener("visibilitychange", () => document.visibilityState === "visible" && soon());
  void import("@tauri-apps/api/event").then(({ listen }) => listen("shared-settings", soon)).catch(() => {
    /* Focus still brings this window up to date */
  });
}
