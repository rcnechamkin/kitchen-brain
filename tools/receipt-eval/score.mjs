// Scores receipt-reading results against the gold labels. Plain Node, no dependencies.
//
//   node score.mjs --gold <goldDir> --results <dir> [--compare <dir2>] [--md report.md] [--json report.json]
//   node score.mjs --selftest
//
// Results: one JSON per receipt image, named <id>@<profile>.json (profile = clean|photo|crumple|faded|dim), shaped
//   {id, profile?, arm, ocrText, retailer, purchasedAt, time, totalCents, subtotalCents,
//    lines:[{raw,name,quantity,size,priceCents,code,item,how,certain}], ms:{preprocess,ocr,parse,model|null}, modelState}
// `item` is the catalog item NAME the pipeline proposed (or null) and `certain` says the pipeline would have treated it as a
// certain match (rule 1 of docs/receipts.md). Gold: <id>.gold.json from gen-sources.mjs.
//
// Line alignment: each predicted line is paired, best name similarity first, with an unused gold line that has the same priceCents and
// a normalised Levenshtein similarity of the names >= 0.7 (>= 0.9 when the predicted price is missing: then any gold price counts).
// Paired = true positive; an unpaired predicted line = false positive; an unpaired gold line = false negative.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const norm = (s) => String(s ?? "").toLowerCase().replace(/[^a-z0-9%]+/g, " ").trim();
function lev(a, b) {
  const m = a.length, n = b.length;
  let prev = Array.from({ length: n + 1 }, (_, j) => j);
  for (let i = 1; i <= m; i++) {
    const cur = [i];
    for (let j = 1; j <= n; j++) cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
    prev = cur;
  }
  return prev[n];
}
export function similarity(a, b) {
  a = norm(a);
  b = norm(b);
  if (!a && !b) return 1;
  return 1 - lev(a, b) / Math.max(a.length, b.length);
}
const squash = (s) => norm(s).replace(/ /g, "");

/** Pair predicted lines with gold lines. Returns {pairs:[[pi,gi]], fp:[pi], fn:[gi]}. */
export function align(pred, gold) {
  const cands = [];
  pred.forEach((p, pi) =>
    gold.forEach((g, gi) => {
      const sim = similarity(p.name, g.name);
      const ok = p.priceCents == null ? sim >= 0.9 : p.priceCents === g.priceCents && sim >= 0.7;
      if (ok) cands.push({ pi, gi, sim, same: p.priceCents === g.priceCents ? 1 : 0 });
    }),
  );
  cands.sort((a, b) => b.sim - a.sim || b.same - a.same || a.pi - b.pi || a.gi - b.gi);
  const usedP = new Set(), usedG = new Set(), pairs = [];
  for (const c of cands) {
    if (usedP.has(c.pi) || usedG.has(c.gi)) continue;
    usedP.add(c.pi);
    usedG.add(c.gi);
    pairs.push([c.pi, c.gi]);
  }
  return { pairs, fp: pred.map((_, i) => i).filter((i) => !usedP.has(i)), fn: gold.map((_, i) => i).filter((i) => !usedG.has(i)) };
}

const blank = () => ({
  receipts: 0, retailer: 0, date: 0, total: 0, time: 0,
  tp: 0, fp: 0, fn: 0, exactName: 0, qty: 0, size: 0, code: 0,
  certainTotal: 0, certainCorrect: 0, certainWrong: 0, review: 0, itemRight: 0, itemWrongOrMissing: 0,
  goldCertain: 0, goldCertainFound: 0, wrongDetails: [], ms: [], modelMs: [], modelUsed: 0, modelFailed: 0,
});

export function scoreOne(gold, res, acc) {
  acc.receipts++;
  acc.retailer += res.retailer === gold.retailer ? 1 : 0;
  acc.date += res.purchasedAt === gold.purchasedAt ? 1 : 0;
  acc.total += res.totalCents === gold.totalCents ? 1 : 0;
  acc.time += (res.time ?? null) === (gold.time ?? null) ? 1 : 0;
  const pred = res.lines ?? [];
  const { pairs, fp, fn } = align(pred, gold.lines);
  acc.tp += pairs.length;
  acc.fp += fp.length;
  acc.fn += fn.length;
  const pairOf = new Map(pairs);
  for (const [pi, gi] of pairs) {
    const p = pred[pi], g = gold.lines[gi];
    acc.exactName += norm(p.name) === norm(g.name) ? 1 : 0;
    acc.qty += (p.quantity ?? 1) === g.qty ? 1 : 0;
    acc.size += squash(p.size) === squash(g.size) ? 1 : 0;
    acc.code += (p.code ?? null) === (g.code ?? null) ? 1 : 0;
    if ((p.item ?? null) === (g.item ?? null)) acc.itemRight += 1;
    else acc.itemWrongOrMissing += 1;
  }
  pred.forEach((p, pi) => {
    if (p.certain && p.item) {
      acc.certainTotal++;
      const gi = pairOf.has(pi) ? pairOf.get(pi) : undefined;
      const g = gi === undefined ? null : gold.lines[gi];
      if (g && g.item === p.item) acc.certainCorrect++;
      else {
        acc.certainWrong++;
        acc.wrongDetails.push({ id: gold.id, line: p.raw ?? p.name, proposed: p.item, gold: g ? g.item : "(no such gold line)" });
      }
    } else acc.review++;
  });
  gold.lines.forEach((g, gi) => {
    if (!g.itemCertain) return;
    acc.goldCertain++;
    const pi = [...pairOf.entries()].find(([, x]) => x === gi)?.[0];
    if (pi !== undefined && pred[pi].certain && pred[pi].item === g.item) acc.goldCertainFound++;
  });
  const ms = res.ms ?? {};
  acc.ms.push((ms.preprocess ?? 0) + (ms.ocr ?? 0) + (ms.parse ?? 0) + (ms.model ?? 0));
  if (ms.model != null) acc.modelMs.push(ms.model);
  if (res.modelState === "used") acc.modelUsed++;
  if (res.modelState === "failed") acc.modelFailed++;
}

const pct = (a, b) => (b ? a / b : null);
const q = (xs, p) => (xs.length ? [...xs].sort((a, b) => a - b)[Math.min(xs.length - 1, Math.floor(p * xs.length))] : null);
export function summarize(a) {
  const P = pct(a.tp, a.tp + a.fp), Rr = pct(a.tp, a.tp + a.fn);
  return {
    receipts: a.receipts,
    retailerAcc: pct(a.retailer, a.receipts), dateAcc: pct(a.date, a.receipts), timeAcc: pct(a.time, a.receipts), totalAcc: pct(a.total, a.receipts),
    lineTP: a.tp, lineFP: a.fp, lineFN: a.fn, linePrecision: P, lineRecall: Rr, lineF1: P != null && Rr != null && P + Rr > 0 ? (2 * P * Rr) / (P + Rr) : null,
    exactNameRate: pct(a.exactName, a.tp), qtyAcc: pct(a.qty, a.tp), sizeAcc: pct(a.size, a.tp), codeAcc: pct(a.code, a.tp),
    certainProposed: a.certainTotal, certainCorrect: a.certainCorrect, wrongAutoApplied: a.certainWrong,
    certainPrecision: pct(a.certainCorrect, a.certainTotal), goldCertainLines: a.goldCertain, goldCertainFound: a.goldCertainFound, certainRecall: pct(a.goldCertainFound, a.goldCertain),
    leftForReview: a.review, alignedItemRight: a.itemRight, alignedItemWrongOrMissing: a.itemWrongOrMissing,
    msMedian: q(a.ms, 0.5), msP90: q(a.ms, 0.9), modelMsMedian: q(a.modelMs, 0.5), modelUsed: a.modelUsed, modelFailed: a.modelFailed,
    wrongDetails: a.wrongDetails,
  };
}

export function loadGold(dir) {
  const g = {};
  for (const f of readdirSync(dir).filter((f) => f.endsWith(".gold.json"))) {
    const j = JSON.parse(readFileSync(join(dir, f), "utf8"));
    g[j.id] = j;
  }
  return g;
}
export function loadResults(dir) {
  return readdirSync(dir)
    .filter((f) => f.endsWith(".json") && f !== "summary.json")
    .map((f) => {
      const j = JSON.parse(readFileSync(join(dir, f), "utf8"));
      const m = f.match(/^(.*?)@(.*)\.json$/);
      return { ...j, id: j.id ?? (m ? m[1] : f), profile: j.profile ?? (m ? m[2] : "all") };
    });
}

export function scoreAll(gold, results) {
  const groups = { overall: blank() };
  const bump = (key, g, r) => scoreOne(g, r, (groups[key] ??= blank()));
  const missing = [];
  for (const r of results) {
    const g = gold[r.id];
    if (!g) {
      missing.push(r.id);
      continue;
    }
    bump("overall", g, r);
    bump("profile:" + r.profile, g, r);
    bump("style:" + r.id.split("-")[0], g, r);
    if (r.profile !== "clean") bump("degraded", g, r);
  }
  const out = {};
  for (const [k, a] of Object.entries(groups)) out[k] = summarize(a);
  out.__noGold = missing;
  return out;
}

const f1 = (x, d = 3) => (x == null ? "n/a" : typeof x === "number" ? (Number.isInteger(x) ? String(x) : x.toFixed(d)) : String(x));
const COLS = [
  ["receipts", "n"], ["retailerAcc", "store"], ["dateAcc", "date"], ["totalAcc", "total"], ["linePrecision", "line P"], ["lineRecall", "line R"], ["lineF1", "F1"],
  ["exactNameRate", "exact name"], ["qtyAcc", "qty"], ["sizeAcc", "size"], ["codeAcc", "code"], ["certainProposed", "certain"], ["wrongAutoApplied", "WRONG certain"],
  ["certainRecall", "certain recall"], ["leftForReview", "to review"], ["msMedian", "ms med"], ["msP90", "ms p90"],
];
export function table(rows) {
  const names = Object.keys(rows).filter((k) => !k.startsWith("__"));
  let md = "| group | " + COLS.map((c) => c[1]).join(" | ") + " |\n|" + "---|".repeat(COLS.length + 1) + "\n";
  for (const n of names) md += `| ${n} | ` + COLS.map((c) => f1(rows[n][c[0]])).join(" | ") + " |\n";
  return md;
}
export function compareTable(a, b, nameA, nameB) {
  const keys = ["linePrecision", "lineRecall", "lineF1", "dateAcc", "retailerAcc", "totalAcc", "certainProposed", "wrongAutoApplied", "certainRecall", "leftForReview", "msMedian", "msP90"];
  let md = `| metric | ${nameA} | ${nameB} | delta |\n|---|---|---|---|\n`;
  for (const k of keys) {
    const x = a.overall[k], y = b.overall[k];
    md += `| ${k} | ${f1(x)} | ${f1(y)} | ${typeof x === "number" && typeof y === "number" ? f1(y - x) : "n/a"} |\n`;
  }
  return md;
}

function selftest() {
  const gold = {
    id: "t-01", retailer: "fred_meyer", purchasedAt: "2026-12-14", time: "17:42", totalCents: 500,
    lines: [
      { name: "BANANAS", qty: 1, size: "1.62 lb", priceCents: 96, code: null, item: "Banana", itemCertain: true },
      { name: "KRO PAPER TWL", qty: 1, size: "6 ROLL", priceCents: 899, code: null, item: "Paper Towels", itemCertain: false },
    ],
  };
  const perfect = {
    id: "t-01", profile: "clean", retailer: "fred_meyer", purchasedAt: "2026-12-14", time: "17:42", totalCents: 500, ms: { preprocess: 1, ocr: 2, parse: 1, model: null },
    lines: [
      { raw: "BANANAS", name: "BANANAS", quantity: 1, size: "1.62 lb", priceCents: 96, code: null, item: "Banana", certain: true },
      { raw: "KRO PAPER TWL", name: "KRO PAPER TWL", quantity: 1, size: "6 ROLL", priceCents: 899, code: null, item: null, certain: false },
    ],
  };
  const ok = scoreAll({ "t-01": gold }, [perfect]).overall;
  const must = (c, m) => {
    if (!c) throw new Error("selftest failed: " + m);
  };
  must(ok.linePrecision === 1 && ok.lineRecall === 1 && ok.lineF1 === 1, "perfect lines score 1.0");
  must(ok.retailerAcc === 1 && ok.dateAcc === 1 && ok.totalAcc === 1 && ok.timeAcc === 1, "perfect header scores 1.0");
  must(ok.exactNameRate === 1 && ok.qtyAcc === 1 && ok.sizeAcc === 1 && ok.codeAcc === 1, "perfect fields score 1.0");
  must(ok.wrongAutoApplied === 0 && ok.certainCorrect === 1 && ok.certainRecall === 1 && ok.leftForReview === 1, "no wrong certain on perfect input");
  const bad = structuredClone(perfect);
  bad.lines[1].item = "Toilet Paper";
  bad.lines[1].certain = true;
  const w = scoreAll({ "t-01": gold }, [bad]).overall;
  must(w.wrongAutoApplied === 1 && w.certainProposed === 2, "an injected wrong certain match is counted");
  const hallucinated = structuredClone(perfect);
  hallucinated.lines.push({ raw: "FRESH BREAD 2.50", name: "FRESH BREAD", quantity: 1, size: "", priceCents: 250, code: null, item: "Bread", certain: true });
  const h = scoreAll({ "t-01": gold }, [hallucinated]).overall;
  must(h.lineFP === 1 && h.wrongAutoApplied === 1 && h.linePrecision < 1 && h.lineRecall === 1, "an invented certain line is a false positive and a wrong certain");
  const missed = structuredClone(perfect);
  missed.lines.pop();
  const m = scoreAll({ "t-01": gold }, [missed]).overall;
  must(m.lineFN === 1 && m.lineRecall === 0.5, "a missed line lowers recall");
  console.log("selftest ok");
}

function main() {
  const args = process.argv.slice(2);
  if (args.includes("--selftest")) return selftest();
  const get = (k) => (args.includes(k) ? args[args.indexOf(k) + 1] : null);
  const gold = loadGold(get("--gold"));
  const A = scoreAll(gold, loadResults(get("--results")));
  let md = `# Receipt eval: ${get("--results")}\n\n${table(A)}\n`;
  const wrong = A.overall.wrongDetails;
  md += `\nWrong certain matches (${wrong.length}):\n` + (wrong.length ? wrong.map((w) => `- ${w.id}: "${w.line}" -> ${w.proposed} (gold: ${w.gold})`).join("\n") : "- none") + "\n";
  const out = { A };
  if (get("--compare")) {
    const B = scoreAll(gold, loadResults(get("--compare")));
    out.B = B;
    md += `\n## Compare\n\nA = ${get("--results")}, B = ${get("--compare")}\n\n${compareTable(A, B, "A", "B")}\n\nB:\n${table(B)}\n`;
  }
  if (get("--md")) writeFileSync(get("--md"), md);
  if (get("--json")) writeFileSync(get("--json"), JSON.stringify(out, null, 1));
  console.log(md);
}
main();
