// The colors, for light and for dark. In Signs a color is a kind of thing, never decoration:
//   late: something is overdue, and nothing else is ever red
//   food: cooking, dinner, groceries        watch: the TV, films        lit: a light that's on
// Everything else is ink on paper, and a button with no kind of its own is ink. No orange (the owner, 2026-12-25).
// test/palette.test.ts checks that words stay readable.
export interface Colors {
  bg: string; card: string; raised: string; line: string; control: string;
  ink: string; soft: string;
  accent: string; onAccent: string;
  late: string; onLate: string;
  food: string; onFood: string; foodPale: string;
  watch: string; onWatch: string; watchPale: string;
  lit: string; onLit: string; unlit: string; onUnlit: string;
}

export const COLORS: { light: Colors; dark: Colors } = {
  light: {
    bg: "#ECEEEA", card: "#F8F9F6", raised: "#DEE2DD", line: "#BFC6C1", control: "#66716E", ink: "#18201F", soft: "#4F5957",
    accent: "#18201F", onAccent: "#ECEEEA", late: "#B3261E", onLate: "#FFFFFF",
    food: "#0E555C", onFood: "#FFFFFF", foodPale: "#CDE3DF", watch: "#2B418A", onWatch: "#FFFFFF", watchPale: "#DAE0F2",
    lit: "#F3CE4A", onLit: "#18201F", unlit: "#2C3437", onUnlit: "#FFFFFF",
  },
  dark: {
    bg: "#0E1213", card: "#161C1E", raised: "#1E2527", line: "#343D40", control: "#6E7976", ink: "#BEC7C4", soft: "#8D9895",
    accent: "#BEC7C4", onAccent: "#0E1213", late: "#7A2822", onLate: "#F0D2CD",
    food: "#529A9B", onFood: "#061516", foodPale: "#102426", watch: "#7489CA", onWatch: "#070B17", watchPale: "#171E33",
    lit: "#937F35", onLit: "#0E1213", unlit: "#252C2E", onUnlit: "#BEC7C4",
  },
};

/** The style.css names: "onLit" -> "--on-lit". */
export const cssName = (key: string): string => "--" + key.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());

/** Put the colors on the page (set from script, which the page's security rules allow), and on the phone's own bars. */
export function paint(dark: boolean): void {
  const root = document.documentElement;
  const c = COLORS[dark ? "dark" : "light"];
  for (const [k, v] of Object.entries(c)) root.style.setProperty(cssName(k), v);
  root.style.colorScheme = dark ? "dark" : "light";
  for (const m of document.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]')) m.content = c.bg;
}
