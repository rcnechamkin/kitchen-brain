// Every set of colors, light and dark: words readable (4.5:1), edges visible (3:1), a lit light never just the color of the others.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { cssName, PALETTES, type Colors } from "../src/palette.ts";

const lum = (hex: string): number => {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: string, b: string): number => {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p) as [number, number];
  return (x + 0.05) / (y + 0.05);
};

test("words and edges can be seen in every set", () => {
  const bad: string[] = [];
  for (const [name, p] of Object.entries(PALETTES))
    for (const mode of ["dark", "light"] as const) {
      const c = p[mode];
      const need = (least: number, pairs: [keyof Colors, keyof Colors][]): void => {
        for (const [a, b] of pairs) if (contrast(c[a], c[b]) < least) bad.push(`${name} ${mode}: ${a} on ${b} is ${contrast(c[a], c[b]).toFixed(2)}`);
      };
      const grounds = ["bg", "card", "raised"] as const;
      need(4.5, [...grounds.flatMap((g): [keyof Colors, keyof Colors][] => [["ink", g], ["soft", g], ["accent", g]]), ["onAccent", "accent"], ["onAccentFill", "accentFill"], ["onLit", "lit"], ["warn", "bg"], ["danger", "bg"], ["ok", "bg"]]);
      need(3, [["control", "bg"], ["accentFill", "bg"], ["litEdge", "bg"], ["danger", "bg"]]);
    }
  assert.deepEqual(bad, []);
});

test("the stylesheet starts out in Delft, with the same colors as the set", () => {
  const css = readFileSync(new URL("../public/style.css", import.meta.url), "utf8");
  const [light, dark] = [css.slice(css.indexOf(":root {")), css.slice(css.indexOf("@media (prefers-color-scheme: dark)"))];
  for (const [part, c] of [[light, PALETTES.delft!.light], [dark, PALETTES.delft!.dark]] as const)
    for (const [k, v] of Object.entries(c)) assert.equal(new RegExp(cssName(k) + ": (#[0-9A-F]{6})", "i").exec(part)?.[1]?.toUpperCase(), v, cssName(k));
});
