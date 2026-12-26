// node --test: DESIGN.md, the parts a machine can check. Something new that needs a size, a gap or a word that isn't here is
// a change to DESIGN.md first.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";

const at = (p: string): URL => new URL(p, import.meta.url);
const css = readFileSync(at("../public/style.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
/** Every value given to a property. */
const given = (prop: string): string[] => [...css.matchAll(new RegExp(`(?<![\\w-])${prop}: ([^;}]+)`, "g"))].map((m) => m[1]!.trim());
const outside = (values: string[], ok: RegExp): string[] => [...new Set(values.filter((v) => !ok.test(v)))];

const SIZE = "var\\(--(tiny|small|text|lead|head|title|big|huge)\\)";
const WEIGHT = "(400|700|830)";
const LINE = "(\\.9|1|1\\.15|1\\.3|1\\.5)";

test("type: eight sizes, three weights, five line heights", () => {
  // Signs that fill the width grow with the screen; on the wall they have one size each. 125% is Large text.
  assert.deepEqual(outside(given("font-size"), new RegExp(`^(${SIZE}|min\\(${SIZE}, \\d+px\\)|clamp\\([\\d.]+rem, [\\d.]+vw, [\\d.]+rem\\)|8\\.5rem|13rem|125%|\\.35em)$`)), []);
  assert.deepEqual(outside(given("font-weight"), new RegExp(`^(${WEIGHT}|100 900)$`)), []);
  assert.deepEqual(outside(given("line-height"), new RegExp(`^${LINE}$`)), []);
  assert.deepEqual(outside(given("font-stretch"), /^(62%|68%|100%|116%|62% 125%)$/), []);
  assert.deepEqual(outside(given("font"), new RegExp(`^(inherit|\\.88em var\\(--mono\\)|${WEIGHT} ${SIZE}(\\/${LINE})? var\\(--sans\\))$`)), []);
});

test("space: 2, 4, 8, 12, 16, 20, 24, 32, 48, 64, 80", () => {
  const px = ["padding", "margin", "gap", "row-gap", "column-gap"].flatMap((p) => ["", "-top", "-right", "-bottom", "-left", "-inline", "-block"].flatMap((s) => given(p + s)))
    .flatMap((v) => v.match(/(?<![\d.])\d*\.?\d+px/g) ?? []);
  assert.deepEqual(outside(px, /^(2|4|8|12|16|20|24|32|48|64|80)px$/), []);
});

test("shape: square, flat, and two weights of line", () => {
  assert.deepEqual(given("border-radius"), []);
  // The dark behind Gemmy's answer is the only shadow, and the strike through a ticked name the only "gradient".
  assert.deepEqual(outside(given("box-shadow"), /^0 0 0 200vmax rgb/), []);
  assert.equal((css.match(/gradient\(/g) ?? []).length, 1);
  assert.doesNotMatch(css, /backdrop-filter|text-shadow|text-transform|letter-spacing: \.|blur\(/);
  const lines = ["border", "border-top", "border-right", "border-bottom", "border-left", "border-width"].flatMap(given).flatMap((v) => v.match(/\d*\.?\d+px/g) ?? []);
  assert.deepEqual(outside(lines, /^(1|2|4|6)px$/), []);
});

test("motion: over in 0.3 s, one curve", () => {
  const secs = [...given("transition"), ...given("animation")].filter((v) => !/linear|infinite|none/.test(v)).flatMap((v) => v.match(/(?<![\w.])\d*\.?\d+m?s\b/g) ?? []);
  assert.deepEqual(outside(secs, /^(\.1s|\.15s|\.2s|\.3s|1s)$/), []);
  assert.doesNotMatch(css, /ease-in[^-]|bounce|elastic/);
});

test("colors come from the palette", () => {
  const rules = css.slice(css.indexOf("scrollbar-color"));
  assert.deepEqual([...new Set(rules.match(/#[0-9a-f]{3,8}\b(?=[\s;,)}])/gi) ?? [])].filter((c) => !/^#(add|ask|fade)$/i.test(c)), ["#fff"], "white is behind the store's own product pictures");
});

/** What someone reads: words in quotes with a space or a capital, comments left out. */
function said(): { file: string; words: string }[] {
  const out: { file: string; words: string }[] = [];
  for (const file of readdirSync(at("../src/"))) {
    const code = readFileSync(at("../src/" + file), "utf8").replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|\s)\/\/.*$/gm, "");
    for (const m of code.matchAll(/"((?:[^"\\\n]|\\.)*)"|`([^`]*)`/g)) {
      const words = m[1] ?? m[2] ?? "";
      if (/^[A-Z][a-z']* |^[A-Z][a-z]+[.!?…]?$/.test(words)) out.push({ file, words });
    }
  }
  return out;
}

test("words: plain, and none of the tells", () => {
  const tells = /—| – |·|→|;|!$|! |\b(simply|seamless\w*|effortless\w*|please|sorry|oops|successfully|something went wrong|unlock|elevate|supercharge|delve|leverage|at a glance|all in one place|get started|submit|let's|don't worry|hang tight|in a bit|the server)\b/i;
  assert.deepEqual(said().filter((s) => tells.test(s.words.replace(/\$\{[^}]*\}/g, ""))).map((s) => `${s.file}: ${s.words}`), []);
});
