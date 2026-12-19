// @vitest-environment jsdom
// Sharing preferences between windows: the shared file (here a map) stands in for settings.json, the shell's commands
// and its "shared-settings" event are mocked.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let file: Record<string, string> = {};
let writes: [string, string][] = [];
let notify: (() => void) | null = null;
/** Saving fails (another window holds the file) */
let failing = false;

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args?: { key: string; value: string }) => {
    if (cmd === "settings_shared_get") return Object.keys(file).length ? { ...file } : null;
    if (cmd === "settings_shared_set" && args) {
      if (failing) throw new Error("busy");
      writes.push([args.key, args.value]);
      file[args.key] = args.value;
      return null;
    }
    throw new Error(`unexpected ${cmd}`);
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (_: string, f: () => void) => {
    notify = f;
    return () => {};
  }),
}));

/** One window's view of a shared key */
function windowValue(initial: string) {
  const w = { value: initial, applied: [] as string[] };
  return {
    w,
    current: () => w.value,
    apply: (v: string) => {
      w.value = v;
      w.applied.push(v);
    },
  };
}

/** Let promises settle and pending writes (150 ms) go out */
const settle = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

async function loadShared() {
  vi.resetModules();
  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
  const m = await import("./shared");
  await settle();
  return m;
}

beforeEach(() => {
  vi.useFakeTimers();
  file = {};
  writes = [];
  notify = null;
  failing = false;
});
afterEach(() => vi.useRealTimers());

describe("shared preferences", () => {
  it("starts the shared file from this window's value when nobody shared it yet", async () => {
    const { share } = await loadShared();
    const x = windowValue("mine");
    share("strand.x", x.current, x.apply);
    await settle(200);
    expect(file["strand.x"]).toBe("mine");
    expect(x.w.applied).toEqual([]);
  });

  it("keeps this window's change when saving it fails", async () => {
    file["strand.x"] = "old";
    const { share, publish } = await loadShared();
    const x = windowValue("old");
    share("strand.x", x.current, x.apply);
    await settle();
    failing = true;
    x.w.value = "new";
    publish("strand.x");
    await settle(200);
    // The file still says "old": that isn't another window's change
    notify?.();
    await settle();
    expect(x.w.value).toBe("new");
    file["strand.x"] = "theirs";
    notify?.();
    await settle();
    expect(x.w.value).toBe("theirs");
  });

  it("takes another window's value at start, and when the shell says the file changed", async () => {
    file["strand.x"] = "theirs";
    const { share } = await loadShared();
    const x = windowValue("mine");
    share("strand.x", x.current, x.apply);
    await settle();
    expect(x.w.value).toBe("theirs");
    // Another window writes; this one is told right away (no focus needed)
    file["strand.x"] = "newer";
    notify?.();
    await settle();
    expect(x.w.value).toBe("newer");
    expect(x.w.applied).toEqual(["theirs", "newer"]);
  });

  it("writes a change shortly after, once for a burst of changes", async () => {
    const { share, publish } = await loadShared();
    const x = windowValue("a");
    share("strand.x", x.current, x.apply);
    await settle(200);
    writes = [];
    // Dragging a splitter: many changes within 150 ms
    for (const v of ["b", "c", "d"]) {
      x.w.value = v;
      publish("strand.x");
      await settle(50);
    }
    expect(writes).toEqual([]);
    await settle(200);
    expect(writes).toEqual([["strand.x", "d"]]);
  });

  it("doesn't take the file's older value while its own write is waiting", async () => {
    file["strand.x"] = "old";
    const { share, publish } = await loadShared();
    const x = windowValue("old");
    share("strand.x", x.current, x.apply);
    await settle();
    x.w.value = "new";
    publish("strand.x");
    // A notification (or focus) arrives before the write goes out
    notify?.();
    await settle();
    expect(x.w.value).toBe("new");
    await settle(200);
    expect(file["strand.x"]).toBe("new");
    expect(x.w.applied).toEqual([]);
  });

  it("checks again on focus", async () => {
    const { share } = await loadShared();
    const x = windowValue("a");
    share("strand.x", x.current, x.apply);
    await settle(200);
    file["strand.x"] = "b";
    window.dispatchEvent(new Event("focus"));
    await settle();
    expect(x.w.value).toBe("b");
  });

  it("doesn't re-apply a value it already took, even if its own copy is stored differently", async () => {
    file["strand.x"] = '{"zoom":1.25}';
    const { share } = await loadShared();
    const w = { value: "", applied: [] as string[] };
    // Like settings.ts: applying adds defaults, so the stored copy differs from the shared text
    share(
      "strand.x",
      () => w.value,
      (v) => {
        w.value = JSON.stringify({ ...JSON.parse(v), theme: "auto" });
        w.applied.push(v);
      },
    );
    await settle();
    notify?.();
    await settle();
    window.dispatchEvent(new Event("focus"));
    await settle();
    expect(w.applied).toEqual(['{"zoom":1.25}']);
  });

  it("keeps keys apart", async () => {
    file = { "strand.a": "A", "strand.b": "B" };
    const { share } = await loadShared();
    const a = windowValue("a");
    const b = windowValue("B");
    share("strand.a", a.current, a.apply);
    share("strand.b", b.current, b.apply);
    await settle();
    expect(a.w.applied).toEqual(["A"]);
    expect(b.w.applied).toEqual([]);
  });
});
