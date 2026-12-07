// Keyboard shortcuts: reading key presses, showing combos on each platform, conflicts and overrides

import { afterEach, describe, expect, it, vi } from "vitest";

/** keymap.ts decides the platform when it loads: load it fresh for one */
async function load(platform: "MacIntel" | "Win32") {
  vi.resetModules();
  vi.stubGlobal("navigator", { platform, userAgent: "", language: "en-US", languages: ["en-US"] });
  return import("./keymap");
}

const key = (k: Partial<KeyboardEvent>) => ({ key: "", code: "", metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, ...k }) as KeyboardEvent;

afterEach(() => vi.unstubAllGlobals());

describe("key presses", () => {
  it("reads ⌘ as Mod on macOS and Ctrl as Mod elsewhere", async () => {
    const mac = await load("MacIntel");
    expect(mac.comboFromEvent(key({ key: "k", code: "KeyK", metaKey: true }))).toBe("Mod+K");
    expect(mac.comboFromEvent(key({ key: "k", code: "KeyK", ctrlKey: true }))).toBe("Ctrl+K");
    const win = await load("Win32");
    expect(win.comboFromEvent(key({ key: "k", code: "KeyK", ctrlKey: true }))).toBe("Mod+K");
  });

  it("uses the physical key, so ⌥ and keyboard layouts don't change it", async () => {
    const mac = await load("MacIntel");
    // ⌥B types "∫" on a US Mac
    expect(mac.comboFromEvent(key({ key: "∫", code: "KeyB", metaKey: true, altKey: true }))).toBe("Mod+Alt+B");
    expect(mac.comboFromEvent(key({ key: "Enter", code: "Enter", metaKey: true, altKey: true }))).toBe("Mod+Alt+Enter");
    expect(mac.comboFromEvent(key({ key: "F7", code: "F7", altKey: true }))).toBe("Alt+F7");
  });

  it("ignores a bare modifier", async () => {
    const mac = await load("MacIntel");
    expect(mac.comboFromEvent(key({ key: "Meta", code: "MetaLeft", metaKey: true }))).toBeNull();
  });

  it("matches an action's combo", async () => {
    const mac = await load("MacIntel");
    expect(mac.matches(key({ key: "k", code: "KeyK", metaKey: true }), "palette")).toBe(true);
    expect(mac.matches(key({ key: "k", code: "KeyK", ctrlKey: true }), "palette")).toBe(false);
  });
});

describe("showing combos", () => {
  it("uses symbols in macOS order", async () => {
    const mac = await load("MacIntel");
    expect(mac.showCombo("Mod+Shift+T")).toBe("⇧⌘T");
    expect(mac.showCombo("Mod+Alt+Enter")).toBe("⌥⌘↵");
    expect(mac.showCombo("Shift+Ctrl+Alt+Mod+X")).toBe("⌃⌥⇧⌘X");
  });

  it("spells them out elsewhere", async () => {
    const win = await load("Win32");
    expect(win.showCombo("Mod+Shift+T")).toBe("Ctrl+Shift+T");
    expect(win.showCombo("Mod+Enter")).toBe("Ctrl+Enter");
  });
});

describe("conflicts and overrides", () => {
  it("finds another action on the same combo, except pairs that never apply together", async () => {
    const k = await load("MacIntel");
    expect(k.conflictOf("settings", "Mod+K")).toBe("palette");
    expect(k.conflictOf("settings", "mod+k")).toBe("palette");
    // The log's search and a diff's find share ⌘F on purpose
    expect(k.conflictOf("find", "Mod+F")).toBeNull();
    expect(k.conflictOf("settings", "Mod+Shift+Y")).toBeNull();
  });

  it("only accepts combos that can't fire while typing", async () => {
    const k = await load("MacIntel");
    expect(k.usable("Mod+K")).toBe(true);
    expect(k.usable("Alt+F7")).toBe(true);
    expect(k.usable("F2")).toBe(true);
    expect(k.usable("Shift+K")).toBe(false);
    expect(k.usable("K")).toBe(false);
  });

  it("overrides a combo, frees the old one, and puts defaults back", async () => {
    const k = await load("MacIntel");
    k.setCombo("palette", "Mod+P");
    expect(k.comboOf("palette")).toBe("Mod+P");
    expect(k.conflictOf("settings", "Mod+K")).toBeNull();
    expect(k.conflictOf("settings", "Mod+P")).toBe("palette");
    // Setting the default again stores no override
    k.setCombo("palette", "Mod+K");
    expect(k.comboOf("palette")).toBe("Mod+K");
    k.setCombo("undo", "Mod+U");
    k.resetAll();
    expect(k.comboOf("undo")).toBe("Mod+Z");
  });
});
