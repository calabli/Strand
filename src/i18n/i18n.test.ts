// Translation: UI text by key, sentences from the core layer by template, and every UI string has its English

import fs from "node:fs";
import path from "node:path";
import { beforeAll, describe, expect, it } from "vitest";
import { en } from "./en";
import { lang, setLang, t, tr, withNote } from ".";

beforeAll(() => setLang("en"));

describe("t", () => {
  it("looks up UI text and fills placeholders", () => {
    expect(lang).toBe("en");
    expect(t("已切换到 {0}", "main")).toBe("Switched to main");
    expect(t("已选 {0} / {1}", 2, 5)).toBe("2 / 5 selected");
  });

  it("returns Chinese in Chinese, and unknown text as is", () => {
    setLang("zh");
    expect(t("已切换到 {0}", "main")).toBe("已切换到 main");
    setLang("en");
    expect(t("一句没有翻译的话")).toBe("一句没有翻译的话");
  });
});

describe("tr", () => {
  it("translates whole sentences and templates", () => {
    expect(tr("还没有打开仓库")).toBe("No repository is open yet");
    expect(tr("打开仓库失败：权限不够")).toBe("Failed to open the repository: 权限不够");
  });

  it("puts reordered placeholders in their places", () => {
    // "比 {0} 领先 {1} 个、落后 {2} 个提交" → "{1} ahead and {2} behind {0}"
    expect(tr("比 origin/main 领先 3 个、落后 1 个提交")).toBe("3 ahead and 1 behind origin/main");
  });

  it("translates what fills a placeholder too", () => {
    expect(tr("打开仓库失败：还没有打开仓库")).toBe("Failed to open the repository: No repository is open yet");
  });

  it("translates joined sentences one by one", () => {
    expect(tr("还没有打开仓库。已切换到 main。")).toBe("No repository is open yet. Switched to main.");
  });

  it("leaves English, empty and missing text alone", () => {
    expect(tr("already English")).toBe("already English");
    expect(tr("")).toBe("");
    expect(tr(null)).toBe("");
  });

  it("appends a note in the current language", () => {
    expect(withNote("Done.", "还没有打开仓库")).toBe("Done. No repository is open yet");
  });
});

/** Every t("…") with Chinese text in the UI has an English entry (a missing one shows Chinese in the English UI) */
it("every UI string has its English", () => {
  const src = path.resolve(import.meta.dirname, "..");
  const files: string[] = [];
  const walk = (d: string) => {
    for (const f of fs.readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, f.name);
      if (f.isDirectory()) walk(p);
      else if (/\.tsx?$/.test(f.name) && !/\.test\.ts$/.test(f.name) && !p.endsWith(path.join("i18n", "en.ts"))) files.push(p);
    }
  };
  walk(src);
  const missing: string[] = [];
  for (const f of files) {
    for (const m of fs.readFileSync(f, "utf8").matchAll(/\bt\(\s*"((?:[^"\\]|\\.)*)"/g)) {
      const key = JSON.parse(`"${m[1]}"`) as string;
      if (/[一-鿿]/.test(key) && !Object.prototype.hasOwnProperty.call(en, key)) missing.push(`${path.relative(src, f)}: ${key}`);
    }
  }
  expect(missing).toEqual([]);
});
