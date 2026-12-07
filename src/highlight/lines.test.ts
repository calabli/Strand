// Rainbow brackets and tags in the file view and diffs (the highlight worker's rules)

import { describe, expect, it } from "vitest";
import { highlightLines } from "./lines";

/** The bracket and tag runs of a text, as "text:kind", line by line joined with " | " */
function marks(text: string, lang: string, complete = true): string {
  const lines = highlightLines(text, lang, complete);
  if (!lines) throw new Error(`no language ${lang}`);
  const src = text.split("\n");
  return lines
    .map((runs, i) =>
      runs
        .filter(([, , k]) => /^(tag-)?br/.test(k))
        .map(([a, b, k]) => `${src[i].slice(a, b)}:${k}`)
        .join(" "),
    )
    .join(" | ");
}

describe("brackets", () => {
  it("colors by depth and cycles through four levels", () => {
    expect(marks("f(a[b{c}])", "javascript")).toBe("(:br0 [:br1 {:br2 }:br2 ]:br1 ):br0");
    expect(marks("((((()))))", "javascript")).toBe("(:br0 (:br1 (:br2 (:br3 (:br0 ):br0 ):br3 ):br2 ):br1 ):br0");
  });

  it("ignores brackets in strings and comments", () => {
    expect(marks('f("(", 1) // )', "javascript")).toBe("(:br0 ):br0");
    expect(marks("x = '[' # ]", "python")).toBe("");
  });

  it("keeps depth across lines", () => {
    expect(marks("fn main() {\n  if x {\n  }\n}", "rust")).toBe("(:br0 ):br0 {:br0 | {:br1 | }:br1 | }:br0");
  });

  it("marks a bracket without a partner in a whole file of a strict language", () => {
    expect(marks("f(a]", "javascript")).toBe("(:br-bad ]:br-bad");
    expect(marks("f(", "javascript")).toBe("(:br-bad");
  });

  it("doesn't mark in diff pieces or lenient languages", () => {
    // A piece of a file: the partner may be outside it
    expect(marks("  }\n}", "javascript", false)).toBe("}:br0 | }:br0");
    // Prose and markup: a lone bracket is normal
    expect(marks("1) first\n2) second", "markdown")).toBe("):br0 | ):br0");
  });
});

describe("tags", () => {
  it("colors an element's start and end tags by depth", () => {
    expect(marks("<a><b/></a>", "xml")).toBe("<:br0 a:br0 >:br0".replace(/:br0/g, ":tag-br0") + " <:tag-br1 b:tag-br1 />:tag-br1 </:tag-br0 a:tag-br0 >:tag-br0");
  });

  it("marks XML tags without a partner in a whole file", () => {
    expect(marks("<a><b></a>", "xml")).toBe("<:tag-br0 a:tag-br0 >:tag-br0 <:tag-br-bad b:tag-br-bad >:tag-br-bad </:tag-br0 a:tag-br0 >:tag-br0");
    expect(marks("<a></b>", "xml")).toBe("<:tag-br-bad a:tag-br-bad >:tag-br-bad </:tag-br-bad b:tag-br-bad >:tag-br-bad");
  });

  it("knows HTML's void elements and implied end tags", () => {
    const html = (s: string) => marks(s, "html");
    // <br> has no end tag: the <p> after it is at the same depth as before
    expect(html("<div><br><p>x</p></div>")).toBe(
      "<:tag-br0 div:tag-br0 >:tag-br0 <:tag-br1 br:tag-br1 >:tag-br1 <:tag-br1 p:tag-br1 >:tag-br1 </:tag-br1 p:tag-br1 >:tag-br1 </:tag-br0 div:tag-br0 >:tag-br0",
    );
    // <li> ends the previous <li>; nothing is marked in HTML
    expect(html("<ul><li>a<li>b</ul>")).toBe(
      "<:tag-br0 ul:tag-br0 >:tag-br0 <:tag-br1 li:tag-br1 >:tag-br1 <:tag-br1 li:tag-br1 >:tag-br1 </:tag-br0 ul:tag-br0 >:tag-br0",
    );
    // Tag names ignore case
    expect(html("<DIV></div>")).toBe("<:tag-br0 DIV:tag-br0 >:tag-br0 </:tag-br0 div:tag-br0 >:tag-br0");
  });

  it("counts brackets and tags separately", () => {
    expect(marks("<a>(</a>", "xml")).not.toContain("tag-br1");
  });
});

it("returns null for a language it doesn't know", () => {
  expect(highlightLines("x", "no-such-language")).toBeNull();
});
