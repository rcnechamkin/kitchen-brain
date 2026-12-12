// Finding a thing in the Pantry by a few typed letters: "pb" won't do, but "pea but",
// "tomatos" and "pasta" (the aisle) will. Best matches first.

const fold = (s: string): string =>
  s.toLowerCase().normalize("NFD").replace(/[̀-ͯ]/g, "").replace(/[^a-z0-9&]+/g, " ").trim();

/** Plural and singular read the same: "tomatoes" ~ "tomato", "limes" ~ "lime". */
const stem = (w: string): string => (w.length > 4 && w.endsWith("es") ? w.slice(0, -2) : w.length > 3 && w.endsWith("s") ? w.slice(0, -1) : w);

const words = (s: string): string[] => fold(s).split(" ").filter(Boolean).map(stem);

/** A typo or two: one slip (a wrong, missing or extra letter) from four letters, two from seven.
 *  Compared with the start of the word, so a half-typed word still counts. */
function near(typed: string, word: string): boolean {
  const allowed = typed.length >= 7 ? 2 : typed.length >= 4 ? 1 : 0;
  if (!allowed) return false;
  // Edit distance from what was typed to every start of the word; keep the best.
  let row = Array.from({ length: word.length + 1 }, (_, j) => j);
  for (let i = 1; i <= typed.length; i++) {
    const next = [i];
    for (let j = 1; j <= word.length; j++) {
      next[j] = Math.min(row[j]! + 1, next[j - 1]! + 1, row[j - 1]! + (typed[i - 1] === word[j - 1] ? 0 : 1));
    }
    row = next;
  }
  return Math.min(...row.slice(Math.max(1, typed.length - allowed))) <= allowed;
}

/** Lower is better; undefined is no match. Every typed word has to land somewhere. */
export function score(query: string, name: string, aisle: string): number | undefined {
  const typed = words(query);
  if (!typed.length) return undefined;
  const own = words(name);
  const place = words(aisle);
  const whole = fold(name);
  if (whole.startsWith(fold(query))) return 0;
  let worst = 0;
  for (const t of typed) {
    const how = own.some((w) => w.startsWith(t))
      ? 1
      : whole.includes(t)
        ? 2
        : own.some((w) => near(t, w))
          ? 3
          : place.some((w) => w.startsWith(t))
            ? 4
            : undefined;
    if (how === undefined) return undefined;
    worst = Math.max(worst, how);
  }
  return worst;
}

/** The typed words name this exact thing (so there's nothing to offer to add). */
export const exact = (query: string, name: string): boolean => words(query).join(" ") === words(name).join(" ");
