// The small grey line under a Kern reply that was not a plain answer. kern-core lists WHICH part was out of reach in
// `degraded` (docs/kern-tab.md); Sprint 3 added "media" (Avrana), "spend-cap" and "personal-provider" to the older
// "inference", "home", "kitchen", "kitchen-key". Tags this app does not know say "Answered without the model", the
// plain fallback, so a new tag from a newer Kern is never shown as a wrong specific claim.

const REACH: Record<string, string> = {
  kitchen: "Couldn't reach the kitchen list",
  "kitchen-key": "Couldn't reach the kitchen list",
  media: "Couldn't reach Avrana",
  home: "Couldn't reach the house",
};

/** The line to show, or null when nothing was degraded. */
export function degradedNote(degraded: readonly string[] | undefined): string | null {
  if (!degraded?.length) return null;
  const notes = new Set<string>();
  let other = false;
  for (const tag of degraded) {
    const said = REACH[tag];
    if (said) notes.add(said);
    else other = true;
  }
  // Something unreachable is the more useful thing to say; the model fallback is only named when it is all there is.
  if (notes.size === 0 && other) notes.add("Answered without the model");
  return [...notes].join(" · ");
}
