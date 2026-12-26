// The app's colors, one set per name, each for light and for dark. Every rule in style.css uses these names, so trying a
// new set means adding it here and nothing else. test/palette.test.ts checks that words stay readable in all of them.
//   lit / on-lit / lit-edge: a light that's on. It's the one warm thing on the screen, so it can be spotted across a room.
//   No orange (the owner, 2026-12-25). Red is only for a problem.
export interface Colors {
  bg: string; card: string; raised: string; line: string; control: string;
  ink: string; soft: string;
  accent: string; onAccent: string;
  /** A solid button. In the dark, words need a pale accent, but a slab of it would outshine a light that's on. */
  accentFill: string; onAccentFill: string;
  lit: string; onLit: string; litEdge: string;
  warn: string; danger: string; ok: string;
}
export interface Palette {
  label: string;
  dark: Colors;
  light: Colors;
}

const YELLOW = {
  dark: { lit: "#F7E9A0", onLit: "#232000", litEdge: "#F7E9A0", warn: "#F7E9A0" },
  light: { lit: "#F5E58C", onLit: "#1F2415", litEdge: "#8F7C1C", warn: "#665700" },
};

export const PALETTES: Record<string, Palette> = {
  delft: {
    label: "Delft",
    dark: { bg: "#0F1624", card: "#182133", raised: "#222D43", line: "#33415C", control: "#7183A6", ink: "#EEF2FA", soft: "#AAB6CC", accent: "#AFCBFF", onAccent: "#0A1B3D", accentFill: "#2F5FC4", onAccentFill: "#FFFFFF", danger: "#FFB4A8", ok: "#6FD3BC", ...YELLOW.dark },
    light: { bg: "#F4F6F9", card: "#FFFFFF", raised: "#E4E9F2", line: "#CBD3E0", control: "#75839B", ink: "#131C2E", soft: "#4A566C", accent: "#1F4FB8", onAccent: "#FFFFFF", accentFill: "#1F4FB8", onAccentFill: "#FFFFFF", danger: "#8C1D18", ok: "#14705F", ...YELLOW.light },
  },
  butter: {
    label: "Butter",
    dark: { bg: "#11181A", card: "#1A2427", raised: "#243135", line: "#35464B", control: "#71878D", ink: "#EDF3F3", soft: "#A9BABE", accent: "#9ADCE8", onAccent: "#06262C", accentFill: "#0F6F86", onAccentFill: "#FFFFFF", danger: "#FFB4A8", ok: "#7FD6A0", ...YELLOW.dark },
    light: { bg: "#F1F4F4", card: "#FFFFFF", raised: "#E2E9EA", line: "#C9D2D4", control: "#75878B", ink: "#142326", soft: "#4A5B5F", accent: "#005A73", onAccent: "#FFFFFF", accentFill: "#005A73", onAccentFill: "#FFFFFF", danger: "#8C1D18", ok: "#1F7346", ...YELLOW.light },
  },
  chalk: {
    label: "Chalk",
    dark: { bg: "#121413", card: "#1D201F", raised: "#282C2A", line: "#3B413E", control: "#7D8782", ink: "#F0F2EF", soft: "#AEB4B0", accent: "#F0F2EF", onAccent: "#191B1A", accentFill: "#F0F2EF", onAccentFill: "#191B1A", danger: "#FFB4A8", ok: "#86D89C", lit: "#DDF3E4", onLit: "#10261A", litEdge: "#DDF3E4", warn: "#F7E9A0" },
    light: { bg: "#F5F5F2", card: "#FFFFFF", raised: "#E6E6E1", line: "#CFCFC8", control: "#7C807D", ink: "#191B1A", soft: "#525654", accent: "#191B1A", onAccent: "#FFFFFF", accentFill: "#191B1A", onAccentFill: "#FFFFFF", danger: "#8C1D18", ok: "#24703F", lit: "#C6E9D3", onLit: "#12281C", litEdge: "#4C8464", warn: "#665700" },
  },
};

export const paletteOf = (name: string): Palette => PALETTES[name] ?? PALETTES.delft!;

/** The style.css names: "onLit" -> "--on-lit". */
export const cssName = (key: string): string => "--" + key.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());

/** Put the chosen colors on the page (set from script, which the page's security rules allow), and on the phone's own bars. */
export function paint(name: string, dark: boolean): void {
  const root = document.documentElement;
  const c = paletteOf(name)[dark ? "dark" : "light"];
  for (const [k, v] of Object.entries(c)) root.style.setProperty(cssName(k), v);
  root.style.colorScheme = dark ? "dark" : "light";
  for (const m of document.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]')) m.content = c.bg;
}
