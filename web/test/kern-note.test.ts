// node --test: the line under a Kern reply says what was out of reach, including the tags Sprint 3 added.
import { test } from "node:test";
import assert from "node:assert/strict";
import { degradedNote } from "../src/kern-note.ts";

test("nothing degraded, nothing said", () => {
  assert.equal(degradedNote(undefined), null);
  assert.equal(degradedNote([]), null);
});

test("each part that was out of reach is named", () => {
  assert.equal(degradedNote(["kitchen"]), "Couldn't reach the kitchen list");
  assert.equal(degradedNote(["kitchen-key"]), "Couldn't reach the kitchen list");
  assert.equal(degradedNote(["media"]), "Couldn't reach Avrana");
  assert.equal(degradedNote(["home"]), "Couldn't reach the house");
  assert.equal(degradedNote(["media", "kitchen"]), "Couldn't reach Avrana · Couldn't reach the kitchen list");
});

test("model fallbacks and tags this app does not know say the plain thing, never a wrong specific one", () => {
  for (const tag of ["inference", "spend-cap", "personal-provider", "something-from-a-newer-kern"]) assert.equal(degradedNote([tag]), "Answered without the model", tag);
  assert.equal(degradedNote(["inference", "media"]), "Couldn't reach Avrana", "an unreachable part is the useful thing to say");
});
