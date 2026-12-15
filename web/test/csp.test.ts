// The server's CSP allows index.html's one inline style by its hash; keep them in step.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

test("index.html's inline style matches the hash in the CSP", () => {
  const html = readFileSync(new URL("../public/index.html", import.meta.url), "utf8");
  const styles = [...html.matchAll(/<style>([\s\S]*?)<\/style>/g)].map((m) => m[1]!);
  assert.equal(styles.length, 1, "one inline style only");
  const hash = "sha256-" + createHash("sha256").update(styles[0]!).digest("base64");
  const lib = readFileSync(new URL("../../src/lib.rs", import.meta.url), "utf8");
  assert.ok(lib.includes(`"${hash}"`), `src/lib.rs INLINE_STYLE_HASH should be ${hash}`);
  assert.ok(!/<script>[^<]/.test(html), "no inline scripts (script-src 'self')");
  assert.ok(!/\sstyle="/.test(html), "no style attributes");
});
