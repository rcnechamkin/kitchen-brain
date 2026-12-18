// WS3 demo: photo -> review -> confirmed -> list ticked -> stock HAVE, against a real Kitchen Brain with real tesseract.
// Synthetic data only. Usage: node demo.mjs <baseUrl> <photo.jpg> <outDir>
import { chromium } from "playwright";
import fs from "node:fs";

const [base, photo, out] = process.argv.slice(2);
fs.mkdirSync(out, { recursive: true });
const browser = await chromium.launch();
const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, serviceWorkers: "block" });
const page = await ctx.newPage();
const log = [];
page.on("console", (m) => m.type() === "error" && log.push("console: " + m.text()));
page.on("pageerror", (e) => log.push("pageerror: " + e.message));
let n = 0;
const shot = async (name) => page.screenshot({ path: `${out}/${String(++n).padStart(2, "0")}-${name}.png` });
const api = async (method, path, body) => {
  const r = await page.request.fetch(base + "/api/v1" + path, { method, data: body, headers: { "x-who": "Demo" } });
  return r.json().catch(() => ({}));
};

// 1. A household that ran out of eggs and butter: both on the list.
await api("POST", "/voice/add", { item: "eggs" });
await api("POST", "/voice/add", { item: "butter" });
await page.goto(base + "/");
await page.waitForTimeout(1500);
if (await page.getByText("Whose phone is this?").count()) {
  await page.getByPlaceholder("Your name").fill("Sam");
  await page.getByRole("button", { name: "Save" }).click();
  await page.waitForTimeout(500);
}
await shot("list-before");

// 2. Kitchen sheet -> Choose a photo (the file is a rendered, degraded synthetic receipt).
await page.click("#kitchen");
await page.getByRole("button", { name: "Choose a photo" }).waitFor();
await shot("kitchen-sheet");
await page.setInputFiles('input[type=file]:not([capture])', photo);
await page.getByText(/Sending|Photo saved|Reading|Waiting/i).first().waitFor({ timeout: 10000 }).catch(() => {});
await shot("uploading");
await page.getByRole("button", { name: "Check", exact: true }).first().waitFor({ timeout: 120000 });
await shot("ready-to-check");

// 3. The review: nothing has changed yet.
const before = await api("GET", "/stock");
await page.getByRole("button", { name: "Check", exact: true }).first().click();
await page.getByText("Check the receipt").waitFor();
await shot("review-top");
// Store and day are required: the photo gave the store; the day comes from the paper (or we pick yesterday).
const sel = page.locator("select").first();
if ((await sel.inputValue()) === "") await sel.selectOption({ label: "Fred Meyer" });
const day = page.locator('input[type="date"]').first();
{
  // The synthetic receipt is dated a few days back; we ran out of eggs and butter just now, so this trip is today's.
  const today = new Date().toISOString().slice(0, 10);
  await day.fill(today);
  await day.dispatchEvent("change");
}
await page.mouse.wheel(0, 600);
await shot("review-lines");

// 4. One uncertain line: choose an item by hand.
const rows = page.locator("li.hist button");
const count = await rows.count();
let tapped = false;
for (let i = 0; i < count && !tapped; i++) {
  const t = (await rows.nth(i).innerText()).trim();
  if (t === "Check") {
    await rows.nth(i).click();
    await shot("line-choose");
    tapped = true;
    const ignore = page.getByRole("button", { name: /Not an item/i }).first();
    if (await ignore.count()) await ignore.click();
    else await page.keyboard.press("Escape");
  }
}
await page.waitForTimeout(500);
await shot("review-after-answer");

// 5. Confirm.
const confirm = page.getByRole("button", { name: /^(Looks right|Confirm)/ }).first();
await confirm.click();
await page.waitForTimeout(2500);
await shot("confirmed");
await page.keyboard.press("Escape");
await page.goto(base + "/");
await page.waitForTimeout(1500);
await shot("list-after");

// 5b. The Pantry: what the receipt bought is now stocked.
try {
  await page.locator("#places").getByText("Pantry").click();
  await page.waitForTimeout(1200);
  await shot("pantry-after");
} catch (e) {
  log.push("pantry: " + e.message.split("\n")[0]);
}

// 6. The facts, from the API.
const lists = await api("GET", "/lists");
const entries = [];
for (const l of lists) {
  const full = await api("GET", "/lists/" + l.id);
  for (const e of full.items ?? []) entries.push({ list: l.name, name: e.name, checked: e.checked });
}
const receipts = await api("GET", "/receipts");
const stockAfter = await api("GET", "/stock");
fs.writeFileSync(`${out}/facts.json`, JSON.stringify({ stockBefore: before, stockAfter, entries, receipts, errors: log }, null, 2));
console.log(JSON.stringify({ entries, receiptCount: Array.isArray(receipts) ? receipts.length : receipts, errors: log }));
await browser.close();
