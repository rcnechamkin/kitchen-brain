// node --test (type stripping): the Kern tab's renderer and stream reader.
import { test } from "node:test";
import assert from "node:assert/strict";
import { inline, parse, plain, safeHref } from "../src/markdown.ts";
import { SseParser } from "../src/sse.ts";

const json = (v: unknown): string => JSON.stringify(v);

test("raw HTML stays text", () => {
  const blocks = parse('<img src="https://evil.example/x.png" onerror="alert(1)"><script>alert(1)</script>');
  assert.equal(blocks.length, 1);
  assert.deepEqual(blocks[0], { t: "p", c: [{ t: "text", s: '<img src="https://evil.example/x.png" onerror="alert(1)"><script>alert(1)</script>' }] });
});

test("images are never fetched: only their words show", () => {
  assert.deepEqual(inline("see ![a cat](https://evil.example/cat.png) here"), [{ t: "text", s: "see a cat here" }]);
  assert.ok(!json(parse("![](https://evil.example/t.gif)")).includes("evil.example"));
  // Not even through a link wrapped round an image.
  assert.ok(!json(parse("[![x](https://evil.example/a.png)](https://ok.example/)")).includes("evil.example"));
});

test("links are http, https or mailto only", () => {
  assert.equal(safeHref("https://example.com/a?b=1"), "https://example.com/a?b=1");
  assert.equal(safeHref("mailto:a@example.com"), "mailto:a@example.com");
  for (const bad of ["javascript:alert(1)", "JaVaScRiPt:alert(1)", "data:text/html,<b>x</b>", "vbscript:x", "file:///etc/passwd", "https://u:p@example.com/", "/relative", ""]) {
    assert.equal(safeHref(bad), null, bad);
  }
  assert.deepEqual(inline("[click](javascript:alert(1))"), [{ t: "text", s: "click" }]);
  assert.deepEqual(inline("[docs](https://example.com)"), [{ t: "link", href: "https://example.com/", c: [{ t: "text", s: "docs" }] }]);
});

test("the usual Markdown", () => {
  const md = "# Plan\n\n**Bold** and *soft* and `code`.\nNext line.\n\n- eggs\n- milk\n\n2. two\n3. three\n\n> quoted\n\n```\nlet x = 1;\n```\n\n---";
  const b = parse(md);
  assert.deepEqual(b.map((x) => x.t), ["h", "p", "ul", "ol", "quote", "pre", "hr"]);
  assert.deepEqual(b[1], { t: "p", c: [{ t: "strong", c: [{ t: "text", s: "Bold" }] }, { t: "text", s: " and " }, { t: "em", c: [{ t: "text", s: "soft" }] }, { t: "text", s: " and " }, { t: "code", s: "code" }, { t: "text", s: "." }, { t: "br" }, { t: "text", s: "Next line." }] });
  assert.equal((b[3] as { start: number }).start, 2);
  assert.equal((b[5] as { s: string }).s, "let x = 1;");
  assert.deepEqual(inline("snake_case_name stays"), [{ t: "text", s: "snake_case_name stays" }]);
  assert.deepEqual(inline("2 * 3 * 4"), [{ t: "text", s: "2 * 3 * 4" }]);
  assert.equal(plain("**Milk** is on the [list](https://x.example)."), "Milk is on the list.");
});

test("server-sent events, however the bytes arrive", () => {
  const p = new SseParser();
  const got = [
    ...p.push(": keep-alive\n\nevent: delta\ndata: {\"text\":\"Hel"),
    ...p.push("lo\"}\r"),
    ...p.push("\n\r\nevent: delta\ndata: {\"text\":\" there\"}\n\n"),
    ...p.push("event: done\ndata: {\"reply\":\"Hello there\",\ndata: \"mode\":\"llm\"}\n"),
    ...p.end(),
  ];
  assert.deepEqual(got, [
    { event: "delta", data: '{"text":"Hello"}' },
    { event: "delta", data: '{"text":" there"}' },
    { event: "done", data: '{"reply":"Hello there",\n"mode":"llm"}' },
  ]);
  assert.deepEqual(new SseParser().push("data: plain\n\n"), [{ event: "message", data: "plain" }]);
});

test("tables: cells, sides, escaped bars, short rows", () => {
  const [t] = parse("| Item | Price |\n|:--|--:|\n| Milk \\| 2% | **$3** |\n| `a|b` |\n\nafter") as any[];
  assert.equal(t.t, "table");
  assert.deepEqual(t.align, ["left", "right"]);
  assert.deepEqual(t.rows[0], [[{ t: "text", s: "Milk | 2%" }], [{ t: "strong", c: [{ t: "text", s: "$3" }] }]]);
  assert.deepEqual(t.rows[1], [[{ t: "code", s: "a|b" }], []]);
  assert.equal(parse("a | b\nplain").length, 1, "a bar alone isn't a table");
  assert.equal(plain("|a|b|\n|-|-|\n|1|2|"), "a\tb\n1\t2");
});

test("lists inside lists, gaps between items, and a paragraph under one", () => {
  const [l, ...rest] = parse("1. one\n   - inner\n     - deeper\n\n2. two\n\n   more\n\ndone") as any[];
  assert.deepEqual([l.t, l.items.length, rest.length], ["ol", 2, 1]);
  assert.equal(l.under[0][0].t, "ul");
  assert.equal(l.under[0][0].under[0][0].t, "ul");
  assert.deepEqual(l.under[1], [{ t: "p", c: [{ t: "text", s: "more" }] }]);
  assert.equal(plain("- a\n  - b\n- c"), "- a\n  - b\n- c");
  // Nesting is bounded: a reply can't make it recurse without end.
  assert.ok(parse(Array.from({ length: 3000 }, (_, n) => " ".repeat(n * 2) + "- x").join("\n")).length >= 1);
});

test("bare addresses are links, without the sentence's full stop, and never inside another link", () => {
  assert.deepEqual(inline("See https://example.com/a_(b)."), [{ t: "text", s: "See " }, { t: "link", href: "https://example.com/a_(b)", c: [{ t: "text", s: "https://example.com/a_(b)" }] }, { t: "text", s: "." }]);
  assert.deepEqual(inline("(https://x.example)")[1], { t: "link", href: "https://x.example/", c: [{ t: "text", s: "https://x.example" }] });
  assert.deepEqual(inline("[https://a.example](https://b.example)"), [{ t: "link", href: "https://b.example/", c: [{ t: "text", s: "https://a.example" }] }]);
  assert.deepEqual(inline("https://u:p@evil.example"), [{ t: "text", s: "https://u:p@evil.example" }]);
});
