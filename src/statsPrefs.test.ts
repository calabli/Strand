// @vitest-environment jsdom
// Statistics preferences go through the shared file like settings, so another window's change shows up here.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let file: Record<string, string> = {};
let notify: (() => void) | null = null;

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args?: { key: string; value: string }) => {
    if (cmd === "settings_shared_get") return Object.keys(file).length ? { ...file } : null;
    if (cmd === "settings_shared_set" && args) {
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

const settle = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

async function load() {
  vi.resetModules();
  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
  const m = await import("./statsPrefs");
  await settle(200);
  return m;
}

beforeEach(() => {
  vi.useFakeTimers();
  localStorage.clear();
  file = {};
  notify = null;
});
afterEach(() => vi.useRealTimers());

describe("statistics preferences", () => {
  it("defaults, and writes changes to the shared file", async () => {
    const p = await load();
    expect(p.statsRange()).toBe("365");
    expect(p.statsAllFiles()).toBe(false);
    expect(p.statsExclude("/r")).toEqual([]);
    p.setStatsRange("30");
    p.setStatsAllFiles(true);
    p.setStatsExclude("/r", ["*.snap"]);
    await settle(200);
    expect(file["strand.statsRange"]).toBe("30");
    expect(file["strand.statsAllFiles"]).toBe("1");
    expect(JSON.parse(file["strand.statsExclude"])).toEqual({ "/r": ["*.snap"] });
    p.setStatsExclude("/r", []);
    await settle(200);
    expect(JSON.parse(file["strand.statsExclude"])).toEqual({});
  });

  it("takes another window's change", async () => {
    const p = await load();
    file["strand.statsRange"] = "all";
    file["strand.statsExclude"] = JSON.stringify({ "/r": ["vendor/**"] });
    notify?.();
    await settle();
    expect(p.statsRange()).toBe("all");
    expect(p.statsExclude("/r")).toEqual(["vendor/**"]);
    expect(p.statsExclude("/other")).toEqual([]);
  });

  it("ignores values it doesn't know", async () => {
    localStorage.setItem("strand.statsRange", "7");
    localStorage.setItem("strand.statsExclude", "[1]");
    const p = await load();
    expect(p.statsRange()).toBe("365");
    expect(p.statsExclude("/r")).toEqual([]);
  });
});
