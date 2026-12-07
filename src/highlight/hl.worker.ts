// The syntax highlighting worker: colors texts off the UI thread (lines.ts) and posts back per-line runs

import { highlightLines, type Tok } from "./lines";

export type { Tok };

self.onmessage = (e: MessageEvent<{ id: number; lang: string; texts: string[]; complete?: boolean }>) => {
  const { id, lang, texts, complete = false } = e.data;
  let out: (Tok[][] | null)[];
  try {
    out = texts.map((t) => highlightLines(t, lang, complete));
  } catch {
    out = texts.map(() => null);
  }
  (self as unknown as Worker).postMessage({ id, out });
};
