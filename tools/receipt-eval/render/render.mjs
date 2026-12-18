// Renders the synthetic receipts (tests/fixtures/receipt-photos/sources/*.txt) as images, clean and degraded, deterministically.
//
//   node render.mjs <sourcesDir> <outDir> [--all]       (run in the Playwright image on NetBox, see tools/receipt-eval/README.md)
//
// Output: <outDir>/<profile>/<id>.jpg. Every receipt gets `clean` plus ONE degraded profile chosen by its place in its store style
// (photo, crumple, faded, dim in turn), or every profile with --all. All randomness comes from a PRNG seeded by id + profile, so a
// second run gives the same pictures (Chromium and its fonts permitting).
import { chromium } from "playwright";
import { readdirSync, readFileSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [src, out] = process.argv.slice(2);
const all = process.argv.includes("--all");
if (!src || !out) throw new Error("usage: node render.mjs <sourcesDir> <outDir> [--all]");

const mulberry32 = (a) => () => {
  a |= 0;
  a = (a + 0x6d2b79f5) | 0;
  let t = Math.imul(a ^ (a >>> 15), 1 | a);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};
const hash = (s) => [...s].reduce((h, c) => (Math.imul(h, 31) + c.charCodeAt(0)) | 0, 7);
const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

// Profile parameters (also the documentation of what each one means). Ranges are [min, max] drawn from the seeded PRNG.
export const PROFILES = {
  clean: { jpeg: 92, table: false, rotate: [0, 0], tilt: [0, 0], blur: 0, noise: 0, vignette: 0, crumple: 0, fade: 0, dim: 1, contrast: 1 },
  photo: { jpeg: [70, 85], table: true, rotate: [-3, 3], tilt: [3, 7], blur: [0.6, 1.0], noise: 0.18, vignette: 0.45, crumple: 0, fade: 0, dim: 1, contrast: 1 },
  crumple: { jpeg: [72, 85], table: true, rotate: [-4, 4], tilt: [2, 6], blur: [0.6, 0.9], noise: 0.15, vignette: 0.4, crumple: [9, 14], fade: 0, dim: 0.95, contrast: 1 },
  faded: { jpeg: [78, 88], table: false, rotate: [-1.5, 1.5], tilt: [0, 2], blur: [0.5, 0.8], noise: 0.08, vignette: 0.1, crumple: 0, fade: 1, dim: 1, contrast: 0.9 },
  dim: { jpeg: [68, 80], table: true, rotate: [-3, 3], tilt: [3, 6], blur: [0.8, 1.2], noise: 0.4, vignette: 0.6, crumple: 0, fade: 0, dim: 0.5, contrast: 1.25 },
};
const DEGRADED = ["photo", "crumple", "faded", "dim"];

const pick = (r, v) => (Array.isArray(v) ? v[0] + (v[1] - v[0]) * r() : v);

function page(text, profile, seed) {
  const r = mulberry32(seed);
  const p = PROFILES[profile];
  const lines = text.replace(/\n+$/, "").split("\n");
  const rotate = pick(r, p.rotate), tiltX = pick(r, p.tilt), tiltY = (r() - 0.5) * 4 * (p.tilt[1] ? 1 : 0), blur = pick(r, p.blur);
  const cr = pick(r, p.crumple);
  const jpeg = Math.round(pick(r, p.jpeg));
  const fs = 22, lh = 28, padX = 44, padY = 40;
  const cols = Math.max(...lines.map((l) => l.length), 32);
  const pw = Math.ceil(cols * fs * 0.6) + padX * 2;
  const ph = lines.length * lh + padY * 2;
  const W = p.table ? pw + 380 : pw + 120;
  const H = p.table ? ph + 340 : ph + 120;
  // faded: washed-out bands and a missing patch, positioned from the PRNG
  const bands = p.fade
    ? [0, 1, 2].map(() => `<div class="band" style="top:${Math.round(padY + r() * (ph - 2 * padY))}px;height:${6 + Math.round(r() * 8)}px"></div>`).join("") +
      `<div class="wash" style="top:${Math.round(r() * ph * 0.6)}px;height:${Math.round(ph * 0.3)}px;left:${Math.round(r() * pw * 0.4)}px;width:${Math.round(pw * 0.5)}px"></div>`
    : "";
  const html = `<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;background:${p.table ? "#5a4632" : "#f2f2ef"}}
body{width:${W}px;height:${H}px;position:relative;overflow:hidden;
  ${p.table ? "background:repeating-linear-gradient(92deg,#5c4733 0 7px,#54402d 7px 15px,#604b36 15px 24px);" : ""}}
#stage{position:absolute;left:${(W - pw) / 2}px;top:${(H - ph) / 2}px;width:${pw}px;height:${ph}px;
  transform:perspective(1400px) rotateZ(${rotate.toFixed(2)}deg) rotateX(${tiltX.toFixed(2)}deg) rotateY(${tiltY.toFixed(2)}deg);
  ${p.table ? "box-shadow:0 18px 30px rgba(0,0,0,.45),0 3px 6px rgba(0,0,0,.4);" : ""}}
#paper{position:absolute;inset:0;background:${profile === "faded" ? "#f6f4ee" : "#fbfaf6"};
  ${cr ? "filter:url(#crumple);" : ""}}
pre{margin:0;position:absolute;left:${padX}px;top:${padY}px;font:${fs}px/${lh}px "Liberation Mono","DejaVu Sans Mono",Courier,monospace;
  color:${profile === "faded" ? "#8d8d88" : "#1b1b1b"};white-space:pre;${profile === "faded" ? "opacity:.78;" : ""}}
.band{position:absolute;left:0;right:0;background:#f6f4ee;opacity:.93}
.wash{position:absolute;background:radial-gradient(closest-side,#f6f4ee 55%,rgba(246,244,238,0));opacity:.85}
#light{position:absolute;inset:0;mix-blend-mode:multiply;pointer-events:none;${cr ? "filter:url(#shade);" : "display:none;"}}
#noise{position:absolute;left:0;top:0;width:${W}px;height:${H}px;filter:url(#grain);opacity:${p.noise};mix-blend-mode:overlay;pointer-events:none}
#vig{position:absolute;left:0;top:0;width:${W}px;height:${H}px;pointer-events:none;
  background:radial-gradient(ellipse at ${35 + Math.round(r() * 30)}% ${30 + Math.round(r() * 30)}%,rgba(0,0,0,0) 35%,rgba(0,0,0,${p.vignette}) 100%)}
#world{position:absolute;inset:0;filter:blur(${blur.toFixed(2)}px) brightness(${p.dim}) contrast(${p.contrast})}
</style></head><body>
<svg width="0" height="0" style="position:absolute"><defs>
 <filter id="crumple" x="-5%" y="-5%" width="110%" height="110%"><feTurbulence type="fractalNoise" baseFrequency="0.011 0.016" numOctaves="3" seed="${seed % 9973}" result="t"/>
   <feDisplacementMap in="SourceGraphic" in2="t" scale="${cr || 0}" xChannelSelector="R" yChannelSelector="G"/></filter>
 <filter id="shade" x="0" y="0" width="100%" height="100%"><feTurbulence type="fractalNoise" baseFrequency="0.011 0.016" numOctaves="3" seed="${seed % 9973}" result="t"/>
   <feDiffuseLighting in="t" lighting-color="#fff" surfaceScale="${(cr || 0) / 2}" diffuseConstant="1.1"><feDistantLight azimuth="225" elevation="55"/></feDiffuseLighting></filter>
 <filter id="grain" x="0" y="0" width="100%" height="100%"><feTurbulence type="fractalNoise" baseFrequency="0.9" numOctaves="2" seed="${(seed >> 3) % 9973}" result="n"/>
   <feColorMatrix type="saturate" values="0"/></filter>
</defs></svg>
<div id="world"><div id="stage"><div id="paper"><pre>${esc(lines.join("\n"))}</pre>${bands}</div><div id="light"></div></div></div>
${p.noise ? '<div id="noise"></div>' : ""}${p.vignette ? '<div id="vig"></div>' : ""}
</body></html>`;
  return { html, W, H, jpeg, params: { rotate, tiltX, tiltY, blur, crumple: cr, jpeg } };
}

const files = readdirSync(src).filter((f) => f.endsWith(".txt")).sort();
const styleCount = {};
const browser = await chromium.launch();
const used = [];
for (const f of files) {
  const id = f.replace(/\.txt$/, "");
  const style = id.split("-")[0];
  const n = (styleCount[style] = (styleCount[style] ?? -1) + 1);
  const profiles = all ? Object.keys(PROFILES) : ["clean", DEGRADED[n % DEGRADED.length]];
  const text = readFileSync(join(src, f), "utf8");
  for (const profile of profiles) {
    const { html, W, H, jpeg, params } = page(text, profile, hash(id + ":" + profile));
    const ctx = await browser.newContext({ viewport: { width: W, height: H }, deviceScaleFactor: 1 });
    const pg = await ctx.newPage();
    await pg.setContent(html);
    await pg.waitForTimeout(50);
    mkdirSync(join(out, profile), { recursive: true });
    await pg.screenshot({ path: join(out, profile, `${id}.jpg`), type: "jpeg", quality: jpeg });
    await ctx.close();
    used.push({ id, profile, W, H, ...params });
  }
}
await browser.close();
writeFileSync(join(out, "profiles-used.json"), JSON.stringify(used, null, 1));
console.log(`rendered ${used.length} images for ${files.length} receipts`);
