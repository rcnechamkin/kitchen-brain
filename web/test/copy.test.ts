// node --test: people only ever read "Gemmy". Any "Kern" left in words the app shows fails here; code, routes, headers and
// comments may keep the internal name.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";

const at = (p: string): URL => new URL(p, import.meta.url);

test("no words on screen say Kern", () => {
  const bad: string[] = [];
  for (const file of readdirSync(at("../src/"))) {
    const code = readFileSync(at("../src/" + file), "utf8").replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|\s)\/\/.*$/gm, "");
    for (const m of code.matchAll(/"[^"\n]*"|`[^`]*`/g)) if (/\bKern\b(?!-Channel)/.test(m[0].replace("X-Kern-Channel", ""))) bad.push(`${file}: ${m[0]}`);
  }
  const html = readFileSync(at("../public/index.html"), "utf8") + readFileSync(at("../public/manifest.webmanifest"), "utf8");
  if (/kern/i.test(html)) bad.push("index.html or the manifest");
  assert.deepEqual(bad, []);
});
