// Generates the synthetic receipt set: printed text (sources/<id>.txt) and gold labels (<id>.gold.json)
// from ONE structured description, so the gold never depends on any OCR or model output.
// Everything here is made up: stores, branches, ids, prices, dates. No household data.
//
//   node gen-sources.mjs <outDir>      (outDir = tests/fixtures/receipt-photos; run on NetBox, not on the PC)
//
// Gold line fields: name (printed product name without code/size/qty), qty, size, priceCents (line total paid),
// code, item (catalog item it certainly is, or null), itemCertain (true only when a deterministic exact name or
// plural match against the catalog is the RIGHT outcome). notItems = price-bearing lines that are not items
// (savings, subtotal, tax, total, tender, fees). arithmeticOff marks a receipt whose printed lines do not add up
// to its printed subtotal on purpose (a discount that is not itemised).
import { createHash } from "node:crypto";
import { mkdirSync, writeFileSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const out = process.argv[2];
if (!out) throw new Error("usage: node gen-sources.mjs <outDir>");

const money = (c) => (c < 0 ? "-" : "") + Math.floor(Math.abs(c) / 100) + "." + String(Math.abs(c) % 100).padStart(2, "0");
const pad = (left, right, W) => left + " ".repeat(Math.max(1, W - left.length - right.length)) + right;

// I(name, size, cents, item, certain, opts): one item line.
//   opts: q quantity (cents is the line total), code, f tax flag, w "1.62 lb @ 0.59/lb" (weight line under the name), pre (a name
//   printed on the line above), up (print the name in the line as given but name differs), dollars (market: "$7" style)
const I = (name, size, cents, item = null, certain = false, o = {}) => ({ name, size, cents, item, certain, q: 1, code: null, f: "F", ...o });

const R = [];
const add = (r) => R.push({ time: null, rid: null, promo: [], tail: [], savings: [], taxRate: 0, showTax: false, tender: "VISA", dateFmt: "mdy4", timeFmt: "12", ...r });

// ---------------------------------------------------------------- Fred Meyer / Kroger (retailer fred_meyer)
add({ id: "fm-01", style: "fm", store: "Store 123  Made-Up Plaza", date: "2026-12-14", time: "17:42", rid: "4821009311772650",
  lines: [I("BANANAS", "1.62 lb", 96, "Banana", true, { w: "1.62 lb @ 0.59/lb" }), I("EGGS", "12 CT", 329, "Eggs", true), I("MILK", "1 GAL", 349, "Milk", true),
    I("BUTTER", "", 858, "Butter", true, { q: 2 }), I("BREAD", "", 249, "Bread", true), I("CHEDDAR CHEESE", "", 449, "Cheddar cheese", true)],
  savings: [{ label: "SAVINGS", cents: 50 }] });
add({ id: "fm-02", style: "fm", store: "Store 123  Made-Up Plaza", date: "2026-12-06", time: "10:21", rid: "4821009311770412", promo: ["SAVE $5 ON $25 - OFFER EXPIRES 12/31/2026", "COUPON VALID THRU 12/20/2026"],
  lines: [I("AVOCADOS", "", 297, "Avocado", true, { q: 3 }), I("YOGURT", "32 OZ", 319, "Yogurt", true), I("SOUR CREAM", "16 OZ", 199, "Sour cream", true), I("GROUND BEEF", "1 LB", 649, "Ground beef", true),
    I("KRO ORG SPINACH", "10OZ", 399, "Spinach")] });
add({ id: "fm-03", style: "fm", store: "Store 123  Made-Up Plaza", date: "2026-12-09", time: "18:05", rid: "4821009311771930", tail: ["RETURN BY 01/08/2027", "FUEL POINTS EARNED 120", "YOU HAVE 340 FUEL POINTS"],
  lines: [I("TOILET PAPER", "12 ROLL", 1299, "Toilet Paper", true, { f: "T" }), I("PAPER TOWELS", "6 ROLL", 899, "Paper Towels", true, { f: "T" }), I("TRASH BAGS", "13GAL", 749, "Trash bags", true, { f: "T" }),
    I("COFFEE", "12 OZ", 899, "Coffee", true), I("KRO CF FILTERS", "200CT", 279, "Coffee filters", false, { f: "T" })], taxRate: 0.0825, showTax: true });
add({ id: "fm-04", style: "fm", store: "Store 219  Made-Up Commons", date: "2026-12-11", time: "07:15", rid: "4821009311772104", dateFmt: "iso",
  lines: [I("CARROTS", "2 LB", 199, "Carrot", true), I("ONIONS", "3 LB", 249, "Onion", true), I("RUSSET POTATOES", "5 LB", 399, "Russet Potatoes", true),
    I("BROCCOLI", "1.05 lb", 209, "Broccoli", true, { w: "1.05 lb @ 1.99/lb" }), I("GARLIC", "", 79, "Garlic", true)] });
add({ id: "fm-05", style: "fm", store: "Store 123  Made-Up Plaza", date: "2026-12-02", time: "16:30", rid: "4821009311768821",
  lines: [I("WHOLE MILK", "1 GAL", 649, "Milk", false, { pre: "ORGANIC VALLEY" }), I("EGGS", "18 CT", 599, "Eggs", false, { pre: "CAGE FREE LARGE" }), I("ORG PEANUT BUTTER", "16OZ", 479, "Peanut Butter", false, { pre: "SIMPLE TRUTH" }),
    I("HONEY", "12 OZ", 749, "Honey", true), I("OATLY OAT MILK", "64OZ", 499, "Oat Milk", false, { code: "0019064664101" })] });
add({ id: "fm-06", style: "fm", store: "Store 219  Made-Up Commons", date: "2026-12-13", time: "12:48", rid: "4821009311772488", tender: "DEBIT",
  lines: [I("TORTILLA CHIPS", "13 OZ", 349, "Tortilla chip", true), I("SALSA", "16 OZ", 329, "Salsa", true), I("AVOCADOS", "", 356, "Avocado", true, { q: 4 }), I("LIMES", "", 100, "Lime", true), I("CILANTRO", "", 99, "Cilantro", true)],
  fees: [{ label: "BAG FEE", cents: 10 }], savings: [{ label: "MFR COUPON", cents: 100 }] });
add({ id: "fm-07", style: "fm", store: "Store 123  Made-Up Plaza", date: "2026-12-15", time: "19:12", rid: "4821009311773010", taxRate: 0.0825, showTax: true,
  lines: [I("KRO PAPER TWL", "6 ROLL", 899, "Paper Towels", false, { f: "T" }), I("SIG SEL OAT MLK", "64OZ", 449, "Oat Milk"), I("PRIV SEL BRD WHT", "20OZ", 219, "Bread"),
    I("FM 2% MILK", "1 GAL", 349, "Milk", false, { code: "0001111041550" }), I("SWANSON CHICKEN BROTH", "32 OZ", 279, "Chicken broth"), I("KRO CHKN BRST", "2.1 lb", 1048, "Chicken breast", false, { w: "2.1 lb @ 4.99/lb" })] });
add({ id: "fm-08", style: "fm", store: "Store 123  Made-Up Plaza", date: "2026-12-04", time: "09:40", rid: "4821009311767302", arithmeticOff: true,
  lines: [I("PASTA SAUCE", "24 OZ", 299, "Pasta sauce", true), I("SPAGHETTI", "16 OZ", 149, "Spaghetti", true), I("PARMESAN CHEESE", "5 OZ", 459, "Parmesan cheese", true), I("GARLIC", "", 69, "Garlic", true)],
  savings: [{ label: "DIGITAL COUPON", cents: 150, hidden: true }] });
add({ id: "fm-09", style: "fm", store: "Store 123  Made-Up Plaza", date: "2026-11-28", time: "15:55", rid: "4821009311765540", taxRate: 0.0825, showTax: true,
  lines: [I("BANANAS", "2.31 lb", 136, "Banana", true, { w: "2.31 lb @ 0.59/lb" }), I("APPLES", "3 LB", 449, "Apple", true), I("STRAWBERRIES", "16 OZ", 399, "Strawberry", true), I("LETTUCE", "", 249, "Lettuce", true),
    I("TOMATOES", "1.4 lb", 279, "Tomato", true, { w: "1.4 lb @ 1.99/lb" }), I("MILK", "1 GAL", 349, "Milk", true), I("EGGS", "12 CT", 658, "Eggs", true, { q: 2 }), I("BACON", "12 OZ", 629, "Bacon", true),
    I("BREAD", "", 249, "Bread", true), I("ORANGE JUICE", "52 OZ", 399, "Orange juice", true), I("SALMON", "1.18 lb", 1179, "Salmon", true, { w: "1.18 lb @ 9.99/lb" }), I("DISH SOAP", "", 349, "Dishwashing Soap", false, { f: "T" }),
    I("PAPER PLATES", "50 CT", 399, "Paper plates", true, { f: "T" }), I("DOG FOOD", "30 LB", 2999, "Dog food", true, { f: "T" })],
  savings: [{ label: "SAVINGS", cents: 225 }], tender: "MASTERCARD" });
add({ id: "fm-10", style: "fm", store: "Store 305  Made-Up Square", date: "2026-12-17", time: "08:02", rid: "4821009311774001", tender: "CASH",
  lines: [I("MILK", "1 GAL", 349, "Milk", true), I("EGGS", "12 CT", 329, "Eggs", true), I("BANANAS", "1.20 lb", 71, "Banana", true, { w: "1.20 lb @ 0.59/lb" })] });
add({ id: "fm-11", style: "fm", store: "Store 123  Made-Up Plaza", date: "2026-12-10", time: "23:03", rid: "4821009311771422", dateFmt: "mdy2",
  lines: [I("ICE CREAM", "48 OZ", 599, "Ice cream", true), I("FROZEN PIZZA", "", 749, null), I("HOT DOGS", "8 CT", 349, "Hot dog", true), I("KETCHUP", "20 OZ", 229, "Ketchup", true), I("YELLOW MUSTARD", "8 OZ", 129, "Yellow Mustard", true)] });
add({ id: "fm-12", style: "fm", store: "Store 305  Made-Up Square", date: "2026-11-22", time: "13:31", rid: "4821009311762019",
  lines: [I("PEPPERS", "3 CT", 399, null), I("CUCUMBER", "", 79, "Cucumber", true), I("CELERY", "", 249, "Celery", true), I("SWEET POTATOES", "2.60 lb", 257, "Sweet Potatoes", true, { w: "2.60 lb @ 0.99/lb" }),
    I("KALE", "", 199, "Kale", true), I("MUSHROOMS", "8 OZ", 279, "Mushroom", true), I("GREEN ONIONS", "", 99, "Green onion", true)], promo: ["Fresh for Everyone", "EXP 12/24/2026 ON SELECT ITEMS"] });

// ---------------------------------------------------------------- Costco (retailer costco)
add({ id: "co-01", style: "co", date: "2026-12-10", time: "14:20", rid: "123-456-4-789", member: "111222333444", dateFmt: "mdy4", timeFmt: "24", showTax: true, tender: "VISA",
  lines: [I("EGGS", "24CT", 749, "Eggs", true, { code: "1000001", f: "A", e: true }), I("KS BATH TISSUE", "30 ROLL", 2199, "Toilet Paper", false, { code: "1850733", f: "A", e: true }), I("OLIVE OIL", "2L", 1899, "Olive Oil", true, { code: "1417444", f: "A", e: true })],
  savings: [{ label: "/1850733", cents: 300, costco: true }] });
add({ id: "co-02", style: "co", date: "2026-12-12", time: "11:38", rid: "210-871-9-022", member: "111222333444", timeFmt: "24", showTax: true, tender: "VISA",
  lines: [I("ROTISSERIE CHICKEN", "", 499, "Rotisserie chicken", true, { code: "87745", f: "A" }), I("KS ORGANIC BANANAS", "3LB", 199, "Banana", false, { code: "30669", f: "A" }), I("KS BUTTER", "4 CT", 1099, "Butter", false, { code: "20285", f: "A" }),
    I("KS ALMOND BUTTER", "27 OZ", 899, "Almond butter", false, { code: "1244558", f: "A" }), I("BACON", "4 PK", 1899, "Bacon", true, { code: "1128273", f: "A" })] });
add({ id: "co-03", style: "co", date: "2026-12-03", time: "16:47", rid: "123-460-2-115", member: "111222333444", timeFmt: "24", showTax: true, taxRate: 0.0825, tender: "AMEX",
  lines: [I("PAPER TOWELS", "12 CT", 2299, "Paper Towels", true, { code: "1713461", f: "T" }), I("KS TRASH BAGS", "200 CT", 2199, "Trash bags", false, { code: "1021333", f: "T" }), I("LAUNDRY DETERGENT", "200 OZ", 2499, "Laundry Detergent", true, { code: "1330112", f: "T" }),
    I("BATTERIES AA", "48 CT", 1999, null, false, { code: "1600884", f: "T" })], savings: [{ label: "/1713461", cents: 400, costco: true }, { label: "/1330112", cents: 500, costco: true }] });
add({ id: "co-04", style: "co", date: "2026-11-30", time: "10:05", rid: "123-455-7-630", member: "111222333444", timeFmt: "24", showTax: true,
  lines: [I("MILK", "2 GAL", 569, "Milk", true, { code: "1100229", f: "A", q: 1 }), I("EGGS", "24CT", 749, "Eggs", true, { code: "1000001", f: "A" }), I("GREEK YOGURT", "48 OZ", 799, "Greek yogurt", true, { code: "1049553", f: "A" }), I("SALMON", "3.12 lb", 3117, "Salmon", true, { code: "1233417", f: "A", w: "3.12 lb @ 9.99/lb" }),
    I("STRAWBERRIES", "2 LB", 699, "Strawberry", true, { code: "34231", f: "A" })] });
add({ id: "co-05", style: "co", date: "2026-12-16", time: "12:12", rid: "210-880-1-307", member: "111222333444", timeFmt: "24", showTax: true, tender: "VISA", arithmeticOff: true,
  lines: [I("COFFEE", "2.5 LB", 1699, "Coffee", true, { code: "1052237", f: "A" }), I("PEANUT BUTTER", "28 OZ", 799, "Peanut Butter", true, { code: "1089211", f: "A" }), I("HONEY", "3 LB", 1199, "Honey", true, { code: "1012204", f: "A" }), I("KS GRANOLA BARS", "40 CT", 1299, "Granola bars", false, { code: "1330874", f: "A" })],
  savings: [{ label: "TPD/COUPON", cents: 200, hidden: true }] });
add({ id: "co-06", style: "co", date: "2026-12-08", time: "17:26", rid: "123-458-6-441", member: "111222333444", timeFmt: "24", showTax: true,
  lines: [I("RICE", "25 LB", 1499, "Rice", true, { code: "1189221", f: "A" }), I("OLIVE OIL", "2L", 1899, "Olive Oil", true, { code: "1417444", f: "A" }), I("ONIONS", "10 LB", 699, "Onion", true, { code: "33211", f: "A" }), I("GARLIC", "3 LB", 599, "Garlic", true, { code: "11880", f: "A" }),
    I("CARROTS", "10 LB", 549, "Carrot", true, { code: "30101", f: "A" }), I("SPAGHETTI", "6 CT", 899, "Spaghetti", true, { code: "1100772", f: "A" })] });
add({ id: "co-07", style: "co", date: "2026-11-24", time: "09:14", rid: "210-866-3-518", member: "111222333444", timeFmt: "24", showTax: true, taxRate: 0.0825,
  lines: [I("KS TOILET PAPER", "30 ROLL", 2199, "Toilet Paper", false, { code: "1850733", f: "T", e: true }), I("DISHWASHER PODS", "115 CT", 1699, "Dishwasher Pods", true, { code: "1390001", f: "T" }), I("HAND SOAP", "3 CT", 1299, "Hand Soap", true, { code: "1381229", f: "T" }),
    I("SHAMPOO", "33 OZ", 1499, "Shampoo", true, { code: "1370045", f: "T" })], savings: [{ label: "/1390001", cents: 300, costco: true }] });
add({ id: "co-08", style: "co", date: "2026-12-01", time: "18:33", rid: "123-457-3-872", member: "111222333444", timeFmt: "24", showTax: true,
  lines: [I("CHICKEN BREAST", "6.40 lb", 1914, "Chicken breast", true, { code: "1210551", f: "A", w: "6.40 lb @ 2.99/lb" }), I("GROUND BEEF", "5 LB", 2495, "Ground beef", true, { code: "1210667", f: "A" }), I("FROZEN BROCCOLI", "5 LB", 899, null, false, { code: "1090334", f: "A" }),
    I("SHREDDED CHEESE", "5 LB", 1599, "Cheese", false, { code: "1072285", f: "A" })], tender: "VISA" });
add({ id: "co-09", style: "co", date: "2026-12-14", time: "13:09", rid: "210-884-8-016", member: "111222333444", timeFmt: "24", showTax: true,
  lines: [I("TORTILLA CHIPS", "36 OZ", 649, "Tortilla chip", true, { code: "1190443", f: "A" }), I("SALSA", "38 OZ", 599, "Salsa", true, { code: "1190551", f: "A" }), I("AVOCADOS", "6 CT", 699, "Avocado", true, { code: "27711", f: "A" }),
    I("LIMES", "3 LB", 549, "Lime", true, { code: "27730", f: "A" }), I("KS SPARKLING WATER", "35 CT", 1099, "Sparkling water", false, { code: "1244990", f: "A" })], tender: "VISA" });

// ---------------------------------------------------------------- Target (retailer target)
add({ id: "tg-01", style: "tg", store: "Store T-1234  Made-Up Mall", date: "2026-12-12", time: "11:03", rid: "102030405", tender: "DEBIT", taxRate: 0.0825, showTax: true,
  lines: [I("SPAGHETTI", "16OZ", 149, "Spaghetti", true, { code: "073-01-0123", f: "F" }), I("GV YOGURT", "32OZ", 319, "Yogurt", false, { code: "071-02-0456", f: "F" })], savings: [{ label: "Circle Offer", cents: 30 }] });
add({ id: "tg-02", style: "tg", store: "Store T-1234  Made-Up Mall", date: "2026-12-05", time: "15:20", rid: "102030998", tender: "REDCARD DEBIT", taxRate: 0.0825, showTax: true,
  lines: [I("UP&UP PAPER TOWELS", "6 ROLL", 699, "Paper Towels", false, { code: "249-06-1220", f: "T" }), I("UP&UP TOILET PAPER", "12 ROLL", 1099, "Toilet Paper", false, { code: "249-06-1288", f: "T" }), I("TRASH BAGS", "30 CT", 849, "Trash bags", true, { code: "249-11-0031", f: "T" }),
    I("LAUNDRY DETERGENT", "92 OZ", 1399, "Laundry Detergent", true, { code: "249-04-0912", f: "T" })], savings: [{ label: "REDcard 5% Off", cents: 202 }] });
add({ id: "tg-03", style: "tg", store: "Store T-2290  Made-Up Center", date: "2026-12-16", time: "18:44", rid: "102031550", tender: "VISA",
  lines: [I("MARKET PANTRY WHT BREAD", "20OZ", 199, "Bread", false, { code: "071-05-2210", f: "F" }), I("GOOD GATHER EGGS", "12CT", 279, "Eggs", false, { code: "071-04-1180", f: "F" }), I("MILK", "1 GAL", 329, "Milk", true, { code: "071-03-0001", f: "F" }),
    I("BANANAS", "", 129, "Banana", true, { code: "4011", f: "F" }), I("GOOD GATHER BUTTER", "16OZ", 399, "Butter", false, { code: "071-03-0212", f: "F" })] });
add({ id: "tg-04", style: "tg", store: "Store T-1234  Made-Up Mall", date: "2026-11-26", time: "10:12", rid: "102029100", tender: "DEBIT", taxRate: 0.0825, showTax: true,
  lines: [I("COFFEE", "12OZ", 849, "Coffee", true, { code: "072-01-0777", f: "F" }), I("CAT LITTER", "20LB", 1299, "Cat litter", true, { code: "070-02-4410", f: "T" }), I("SHAMPOO", "13OZ", 599, "Shampoo", true, { code: "250-01-3321", f: "T" }), I("CONDITIONER", "13OZ", 599, "Conditioner", true, { code: "250-01-3322", f: "T" }),
    I("TOOTHPASTE", "4.1OZ", 349, "Toothpaste", true, { code: "250-02-1100", f: "T" })], savings: [{ label: "Circle Offer", cents: 100 }, { label: "Circle Offer", cents: 150 }] });
add({ id: "tg-05", style: "tg", store: "Store T-2290  Made-Up Center", date: "2026-12-09", time: "12:30", rid: "102030344", tender: "VISA", arithmeticOff: true,
  lines: [I("PASTA SAUCE", "24OZ", 229, "Pasta sauce", true, { code: "071-07-0345", f: "F" }), I("PENNE", "16OZ", 149, "Penne", true, { code: "071-07-0301", f: "F" }), I("PARMESAN CHEESE", "8OZ", 429, "Parmesan cheese", true, { code: "071-03-0990", f: "F" })],
  savings: [{ label: "Target Circle", cents: 100, hidden: true }] });
add({ id: "tg-06", style: "tg", store: "Store T-1234  Made-Up Mall", date: "2026-12-13", time: "09:58", rid: "102030720", tender: "DEBIT", taxRate: 0.0825, showTax: true,
  lines: [I("DISH SOAP", "19OZ", 369, "Dishwashing Soap", true, { code: "249-03-1002", f: "T" }), I("HAND SOAP", "11OZ", 299, "Hand Soap", true, { code: "249-03-1040", f: "T" }), I("CLOROX WIPES", "75CT", 449, "Clorox Wipes", true, { code: "249-03-2201", f: "T" }),
    I("GLASS CLEANER", "23OZ", 299, "Glass Cleaner", true, { code: "249-03-2211", f: "T" }), I("RAZORS", "4CT", 1299, "Razors", true, { code: "250-05-0066", f: "T" })] });
add({ id: "tg-07", style: "tg", store: "Store T-2290  Made-Up Center", date: "2026-12-17", time: "14:36", rid: "102031801", tender: "VISA", tail: ["RETURN BY 01/16/2027"],
  lines: [I("APPLES", "3LB", 499, "Apple", true, { code: "4131", f: "F" }), I("YOGURT", "32OZ", 349, "Yogurt", true, { code: "071-02-0450", f: "F" }), I("CHEDDAR CHEESE", "8OZ", 299, "Cheddar cheese", true, { code: "071-03-0111", f: "F" }), I("CRACKERS", "10OZ", 279, "Cracker", true, { code: "071-06-0030", f: "F" })] });
add({ id: "tg-08", style: "tg", store: "Store T-1234  Made-Up Mall", date: "2026-12-01", time: "19:21", rid: "102029980", tender: "VISA", taxRate: 0.0825, showTax: true,
  lines: [I("ICE CREAM", "48OZ", 549, "Ice cream", true, { code: "071-08-0101", f: "F" }), I("POPCORN", "", 299, "Popcorn", true, { code: "071-06-0500", f: "F" }), I("CHOCOLATE CHIP", "12OZ", 349, "Chocolate chip", true, { code: "071-06-0640", f: "F" }), I("SPARKLING WATER", "12PK", 549, "Sparkling water", true, { code: "071-09-0201", f: "F" }),
    I("PAPER PLATES", "50CT", 399, "Paper plates", true, { code: "249-07-0050", f: "T" })] });

// ---------------------------------------------------------------- Farmers' market and small shops (retailer = snake_case of the stall)
add({ id: "mk-01", style: "mk", shop: ["SATURDAY MARKET", "Sunrise Farm Stand"], retailer: "sunrise_farm_stand", date: "2026-12-05", dateFmt: "mdy2", tender: "CASH", paid: 3000,
  lines: [I("Tomatoes", "2lb", 700, "Tomato", true), I("Eggs doz", "", 600, "Eggs"), I("Honey", "", 1200, "Honey", true), I("Kale bunch", "", 300, "Kale")] });
add({ id: "mk-02", style: "mk", shop: ["PIKE & POPLAR GROWERS", "Sat Market Stall 14"], retailer: "pike_and_poplar_growers", date: "2026-11-28", dateFmt: "mdy2", tender: "CASH", paid: 4000, dollars: true,
  lines: [I("Squash", "", 400, "Butternut squash"), I("Carrots", "", 300, "Carrot", true), I("Garlic", "", 200, "Garlic", true), I("Potatoes", "", 500, "Potato", true), I("Leeks", "", 300, "Leek", true)] });
add({ id: "mk-03", style: "mk", shop: ["GREEN HOLLOW FARM", "Fresh Local Produce"], retailer: "green_hollow_farm", date: "2026-12-12", dateFmt: "text", tender: "VENMO", paid: null,
  lines: [I("Apples", "3lb", 600, "Apple", true), I("Pears", "2lb", 500, "Pear", true), I("Cider", "", 800, null), I("Pumpkin", "", 500, "Pumpkin", true)] });
add({ id: "mk-04", style: "mk", shop: ["Hearth & Crumb Bakery"], retailer: "hearth_and_crumb_bakery", date: "2026-12-07", dateFmt: "mdy4", time: "08:21", timeFmt: "12", rid: "55012", tender: "VISA", paid: null,
  lines: [I("Sourdough", "", 800, "Sourdough bread"), I("Croissant", "", 900, "Croissant", true, { q: 2 }), I("Baguette", "", 450, "Baguette", true), I("Bagel", "", 600, "Bagel", true, { q: 4 })] });
add({ id: "mk-05", style: "mk", shop: ["MILLER'S MEAT MARKET"], retailer: "millers_meat_market", date: "2026-12-15", dateFmt: "mdy4", time: "16:40", timeFmt: "12", rid: "88231", tender: "DEBIT", paid: null,
  lines: [I("Pork chop", "1.80 lb", 1798, "Pork chop", true, { w: "1.80 lb @ 9.99/lb" }), I("Sausage", "1.10 lb", 1099, "Sausage", true, { w: "1.10 lb @ 9.99/lb" }), I("Chicken thigh", "2.40 lb", 1176, "Chicken thigh", true, { w: "2.40 lb @ 4.90/lb" }), I("Bacon", "", 899, "Bacon", true)] });
add({ id: "mk-06", style: "mk", shop: ["BEAN THERE ROASTERS"], retailer: "bean_there_roasters", date: "2026-11-21", dateFmt: "mdy2", time: "09:05", timeFmt: "12", rid: "7710", tender: "VISA", paid: null,
  lines: [I("Whole bean coffee", "12oz", 1500, "Coffee"), I("Whole bean coffee", "12oz", 1500, "Coffee"), I("Tea", "", 900, "Tea", true)] });
add({ id: "mk-07", style: "mk", shop: ["NATURAL GROCERS", "Made-Up Branch 9"], retailer: "natural_grocers", date: "2026-12-10", dateFmt: "mdy4", time: "17:10", timeFmt: "12", rid: "330418", tender: "VISA", paid: null, taxRate: 0.0825, showTax: true,
  lines: [I("ORG MILK", "64OZ", 549, "Milk"), I("EGGS", "12CT", 599, "Eggs", true), I("BULK ALMONDS", "0.55 lb", 385, "Almond"), I("KOMBUCHA", "16OZ", 349, null, false, { f: "T" }), I("TOOTHPASTE", "4OZ", 599, "Toothpaste", true, { f: "T" })] });
add({ id: "mk-08", style: "mk", shop: ["RIVERBEND FARMERS MARKET", "Stall 22  Jam & Preserves"], retailer: "riverbend_farmers_market", date: "2026-12-13", dateFmt: "mdy4", tender: "CASH", paid: 5000, promo: ["EXPIRES 12/31/2026 BUY 3 GET 1"],
  lines: [I("Strawberry jam", "", 800, "Jam"), I("Apple butter", "", 900, "Apple butter", true), I("Pickles", "", 700, "Pickle", true), I("Maple syrup", "8oz", 1200, "Maple Syrup", true)] });

// ---------------------------------------------------------------- build text + gold
const DNAME = { fm: "FRED MEYER", co: "COSTCO WHOLESALE", tg: "TARGET" };
const RET = { fm: "fred_meyer", co: "costco", tg: "target" };
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
function dateStr(d, fmt) {
  const [y, m, dd] = d.split("-");
  if (fmt === "iso") return d;
  if (fmt === "mdy2") return `${m}/${dd}/${y.slice(2)}`;
  if (fmt === "text") return `${MONTHS[+m - 1]} ${+dd}, ${y}`;
  return `${m}/${dd}/${y}`;
}
function timeStr(t, fmt) {
  if (!t) return "";
  const [h, mi] = t.split(":").map(Number);
  if (fmt === "24") return `${String(h).padStart(2, "0")}:${String(mi).padStart(2, "0")}`;
  return `${String(h % 12 || 12).padStart(2, "0")}:${String(mi).padStart(2, "0")} ${h >= 12 ? "PM" : "AM"}`;
}
const group4 = (s) => s.replace(/(.{4})/g, "$1 ").trim();

function build(r) {
  const W = r.style === "co" ? 42 : r.style === "mk" ? 34 : 40;
  const t = [];
  let notItems = 0;
  const priced = (left, c, flag = "") => {
    t.push(pad(left, money(c) + (flag ? " " + flag : ""), W));
  };
  // header
  if (r.style === "fm") {
    t.push("FRED MEYER", r.store, "Portland OR", "", ...r.promo);
    if (r.promo.length) t.push("");
    t.push(`${dateStr(r.date, r.dateFmt)} ${timeStr(r.time, r.timeFmt)}`.trim(), `TC# ${group4(r.rid)}`, "");
  } else if (r.style === "co") {
    t.push("COSTCO WHOLESALE", "Portland #999", `Whse: ${r.rid.split("-")[0]} Trn: ${r.rid.split("-")[1]} Reg: ${r.rid.split("-")[2]} Seq: ${r.rid.split("-")[3]}`,
      `${dateStr(r.date, r.dateFmt)} ${timeStr(r.time, r.timeFmt)}`, `Member ${r.member}`, "");
  } else if (r.style === "tg") {
    t.push("TARGET", r.store, `Order # ${r.rid}`, `${dateStr(r.date, r.dateFmt)} ${timeStr(r.time, r.timeFmt)}`, "");
  } else {
    t.push(...r.shop, ...r.promo);
    t.push(`${dateStr(r.date, r.dateFmt)}${r.time ? " " + timeStr(r.time, r.timeFmt) : ""}`);
    if (r.rid) t.push(`Trans: ${r.rid}`);
    t.push("");
  }
  const gl = [];
  let sum = 0;
  let taxable = 0;
  for (const l of r.lines) {
    const unit = l.q > 1 ? l.cents / l.q : null;
    if (unit !== null && !Number.isInteger(unit)) throw new Error(`${r.id} ${l.name}: quantity does not divide`);
    sum += l.cents;
    if (l.f === "T") taxable += l.cents;
    let printedName = l.name;
    if (r.style === "fm") {
      if (l.pre) t.push(l.pre);
      if (l.w) {
        t.push(printedName);
        priced(l.w + "  ", l.cents, l.f);
      } else {
        const left = [printedName, l.size, l.code].filter(Boolean).join(" ");
        priced(left, l.cents, l.f);
      }
    } else if (r.style === "co") {
      if (l.w) t.push(`${l.e ? "E " : "  "}${l.code} ${printedName}`), priced("  " + l.w, l.cents, l.f);
      else priced(`${l.e ? "E " : "  "}${l.code} ${[printedName, l.size].filter(Boolean).join(" ")}`, l.cents, l.f);
    } else if (r.style === "tg") {
      priced(`${l.code} ${[printedName, l.size].filter(Boolean).join(" ")}`, l.cents, l.f);
    } else {
      if (l.w) {
        t.push(printedName);
        priced(l.w + "  ", l.cents, r.showTax && l.f === "T" ? "T" : "");
      } else if (r.dollars) t.push(pad([printedName, l.size].filter(Boolean).join(" "), "$" + l.cents / 100, W));
      else priced([printedName, l.size].filter(Boolean).join(" "), l.cents, r.showTax && l.f === "T" ? "T" : "");
    }
    if (l.q > 1) t.push(`${l.q} @ ${money(unit)}`);
    const fullName = l.pre ? `${l.pre} ${l.name}` : l.name;
    gl.push({ name: fullName, qty: l.q, size: l.size, priceCents: l.cents, code: l.code ?? null, item: l.item, itemCertain: !!l.certain });
  }
  // fees, savings
  let net = sum;
  for (const f of r.fees ?? []) {
    priced(f.label, f.cents, "T");
    net += f.cents;
    notItems++;
  }
  for (const s of r.savings) {
    net -= s.cents;
    if (s.hidden) continue;
    notItems++;
    if (s.costco) t.push(pad(`  ${s.label}`, `${money(s.cents)}-`, W));
    else t.push(pad(s.label, money(-s.cents), W));
  }
  const tax = Math.round(r.taxRate * taxable);
  const total = net + tax;
  if (r.style !== "mk" || r.savings.length || r.showTax) {
    priced(r.style === "tg" ? "Subtotal" : "SUBTOTAL", net);
    notItems++;
  }
  if (r.showTax) {
    priced(r.style === "tg" ? "Tax" : "TAX", tax);
    notItems++;
  }
  priced(r.style === "co" ? "**** TOTAL" : r.style === "tg" ? "Total" : "TOTAL", total);
  notItems++;
  if (r.style === "mk" && r.tender === "CASH" && r.paid) {
    priced("CASH", r.paid);
    priced("CHANGE", r.paid - total);
    notItems += 2;
  } else if (r.style !== "mk" || r.rid) {
    priced(r.tender, total);
    notItems++;
  } else {
    t.push(`PAID ${r.tender}`);
  }
  if (r.style === "co") t.push(`ITEMS SOLD ${r.lines.length}`);
  t.push(...r.tail);
  t.push(r.style === "mk" ? "Thank you!" : "THANK YOU FOR SHOPPING");
  const gold = {
    id: r.id,
    retailer: r.retailer ?? RET[r.style],
    purchasedAt: r.date,
    time: r.time ?? null,
    receiptId: r.rid ? (r.style === "fm" ? r.rid : r.rid) : null,
    subtotalCents: r.style === "mk" && !r.savings.length && !r.showTax ? null : net,
    totalCents: total,
    savingsCents: r.savings.reduce((a, s) => a + s.cents, 0),
    arithmeticOff: !!r.arithmeticOff,
    notItems,
    lines: gl,
  };
  if (r.style === "mk" && r.rid) gold.receiptId = r.rid;
  // the printed lines sum to the subtotal unless a discount was left off the paper on purpose
  const printedSavings = r.savings.filter((s) => !s.hidden).reduce((a, s) => a + s.cents, 0);
  const printedNet = sum + (r.fees ?? []).reduce((a, f) => a + f.cents, 0) - printedSavings;
  if ((printedNet === net) === gold.arithmeticOff) throw new Error(`${r.id}: arithmeticOff flag does not match the lines`);
  return { text: t.join("\n") + "\n", gold, W };
}

mkdirSync(join(out, "sources"), { recursive: true });
let n = 0;
for (const r of R) {
  const { text, gold, W } = build(r);
  for (const line of text.split("\n")) if (line.length > W + 8) throw new Error(`${r.id}: line too long: ${line}`);
  writeFileSync(join(out, "sources", `${r.id}.txt`), text);
  writeFileSync(join(out, `${r.id}.gold.json`), JSON.stringify(gold, null, 2) + "\n");
  n++;
}
writeFileSync(join(out, "catalog-extra.json"), JSON.stringify(["Trash bags", "Coffee filters", "Dog food", "Cat litter", "Granola bars", "Sparkling water", "Paper plates"], null, 2) + "\n");

// manifest of sources + gold (+ catalog-extra)
const files = [...readdirSync(join(out, "sources")).map((f) => "sources/" + f), ...readdirSync(out).filter((f) => f.endsWith(".gold.json")), "catalog-extra.json"].sort();
writeFileSync(join(out, "MANIFEST.sha256"), files.map((f) => `${createHash("sha256").update(readFileSync(join(out, f))).digest("hex")}  ${f}`).join("\n") + "\n");
console.log(`wrote ${n} receipts`);
