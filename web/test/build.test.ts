// node --test: the built page names this build's files, so a cached older copy of one is never used with it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { stamp } from "../stamp.mjs";

test("app.js and style.css are asked for by build", async () => {
  const page = stamp(await readFile(new URL("../public/index.html", import.meta.url), "utf8"), "b9");
  assert.match(page, /<script src="\/app\.js\?v=b9" defer>/);
  assert.match(page, /<link rel="stylesheet" href="\/style\.css\?v=b9">/);
  assert.doesNotMatch(page, /"\/(app\.js|style\.css)"/);
  assert.throws(() => stamp("<html></html>", "b9"), "a page it can't stamp stops the build");
});
