// EVALUATION stand-in for WS4's kern-jobs runner (WS3, sprint 2). Speaks the RULES2 job contract for kind
// "receipt_extract" on top of a llama-server (Qwen3.5-4B, thinking off). Plain Node, no dependencies.
// Run ONLY on NetBox in a throwaway container (see llama/start-shim.sh), never on the PC.
//
//   POST   /v1/jobs      {kind, requestId, input:{text}, deadlineSecs} -> 202 {id, state:"queued"} (same requestId -> same job)
//   GET    /v1/jobs/{id} -> {id, state, result, error}      DELETE /v1/jobs/{id} -> cancels     GET /v1/health
// Bearer token: the file named by JOBS_TOKEN_FILE (required; no file = refuses to start). One job at a time.
// Env: JOBS_PORT (8710), JOBS_HOST (127.0.0.1), LLAMA_URL (http://127.0.0.1:18110), PROMPT_FILE (next to this file).
// `node jobs-shim.mjs --selftest` checks the logic against a stubbed llama (no model, no network beyond loopback).
import http from "node:http";
import fs from "node:fs";
import crypto from "node:crypto";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const SELFTEST = process.argv.includes("--selftest");

const SCHEMA = {
  type: "object",
  properties: {
    merchant: { type: ["string", "null"] },
    purchasedAt: { type: ["string", "null"] },
    lines: {
      type: "array",
      items: {
        type: "object",
        properties: {
          text: { type: "string" },
          name: { type: "string" },
          qty: { type: ["number", "null"] },
          unitPrice: { type: ["number", "null"] },
          total: { type: ["number", "null"] },
        },
        required: ["text", "name", "qty", "unitPrice", "total"],
        additionalProperties: false,
      },
    },
    subtotal: { type: ["number", "null"] },
    total: { type: ["number", "null"] },
  },
  required: ["merchant", "purchasedAt", "lines", "subtotal", "total"],
  additionalProperties: false,
};

function loadPrompt() {
  const p = process.env.PROMPT_FILE || path.join(here, "receipt-extract.prompt.txt");
  const raw = fs.readFileSync(p, "utf8");
  const cut = raw.indexOf("\n---\n");
  return cut >= 0 ? raw.slice(cut + 5) : raw;
}

/** Keep the contract's shape whatever the model said: strings or null, numbers or null, date as YYYY-MM-DD or null. */
export function shape(o) {
  const str = (v) => (typeof v === "string" && v.trim() ? v : null);
  const num = (v) => (typeof v === "number" && Number.isFinite(v) ? v : null);
  const day = (v) => (typeof v === "string" && /^\d{4}-\d{2}-\d{2}$/.test(v) ? v : null);
  const lines = Array.isArray(o?.lines) ? o.lines : [];
  return {
    merchant: str(o?.merchant),
    purchasedAt: day(o?.purchasedAt),
    lines: lines
      .filter((l) => l && typeof l.name === "string" && l.name.trim())
      .map((l) => ({ text: typeof l.text === "string" ? l.text : l.name, name: l.name.trim(), qty: num(l.qty), unitPrice: num(l.unitPrice), total: num(l.total) })),
    subtotal: num(o?.subtotal),
    total: num(o?.total),
  };
}

async function extract(text, llamaUrl, signal) {
  const nLines = text.split("\n").filter((l) => l.trim()).length;
  const body = {
    messages: [{ role: "user", content: loadPrompt() + "\n" + text + "\n\nAnswer:" }],
    temperature: 0,
    max_tokens: Math.min(4000, 200 + 120 * nLines),
    response_format: { type: "json_schema", json_schema: { name: "receipt", strict: true, schema: SCHEMA } },
    chat_template_kwargs: { enable_thinking: false },
    cache_prompt: true,
  };
  const t0 = Date.now();
  // node:http, not fetch: a 4B model on this CPU class can take over 5 minutes, and fetch gives up on headers after 300 s.
  const j = await new Promise((resolve, reject) => {
    const u = new URL(llamaUrl + "/v1/chat/completions");
    const r = http.request(u, { method: "POST", headers: { "content-type": "application/json" }, signal, timeout: 0 }, (res) => {
      let raw = "";
      res.on("data", (c) => (raw += c));
      res.on("end", () => (res.statusCode === 200 ? resolve(JSON.parse(raw)) : reject(new Error("llama " + res.statusCode))));
    });
    r.on("error", reject);
    r.end(JSON.stringify(body));
  });
  const content = j.choices?.[0]?.message?.content ?? "";
  const parsed = JSON.parse(content);
  return { result: shape(parsed), ms: Date.now() - t0, usage: j.usage ?? null, timings: j.timings ?? null };
}

export function makeServer({ token, llamaUrl, log = () => {} }) {
  const jobs = new Map(); // id -> job
  const byRequest = new Map();
  const queue = [];
  let working = false;

  async function pump() {
    if (working) return;
    working = true;
    while (queue.length) {
      const job = jobs.get(queue.shift());
      if (!job || job.state !== "queued") continue;
      if (job.deadlineAt && Date.now() > job.deadlineAt) {
        job.state = "failed";
        job.error = "deadline passed before it started";
        continue;
      }
      job.state = "running";
      job.abort = new AbortController();
      try {
        const out = await extract(job.text, llamaUrl, job.abort.signal);
        if (job.state === "running") {
          job.result = out.result;
          job.state = "done";
          job.meta = { ms: out.ms, usage: out.usage, timings: out.timings };
        }
      } catch (e) {
        if (job.state === "running") {
          job.state = "failed";
          job.error = String(e?.message || e).slice(0, 200);
        }
      }
      log(`job ${job.id} ${job.state} ${job.meta?.ms ?? ""}`);
    }
    working = false;
  }

  const view = (j) => ({ id: j.id, state: j.state, result: j.result ?? null, error: j.error ?? null });
  const send = (res, code, obj) => {
    res.writeHead(code, { "content-type": "application/json" });
    res.end(JSON.stringify(obj));
  };

  return http.createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    if (req.method === "GET" && url.pathname === "/v1/health") return send(res, 200, { ok: true, queued: queue.length, working });
    if (!url.pathname.startsWith("/v1/jobs")) return send(res, 404, { error: "not found" });
    const auth = req.headers.authorization || "";
    const want = Buffer.from("Bearer " + token);
    const got = Buffer.from(auth);
    if (got.length !== want.length || !crypto.timingSafeEqual(got, want)) return send(res, 401, { error: "unauthorized" });
    const m = url.pathname.match(/^\/v1\/jobs\/([^/]+)$/);
    if (req.method === "POST" && url.pathname === "/v1/jobs") {
      let raw = "";
      for await (const c of req) {
        raw += c;
        if (raw.length > 1_000_000) return send(res, 413, { error: "too big" });
      }
      let b;
      try {
        b = JSON.parse(raw);
      } catch {
        return send(res, 400, { error: "bad json" });
      }
      if (b.kind !== "receipt_extract") return send(res, 400, { error: "unknown kind" });
      if (typeof b.requestId !== "string" || !b.requestId) return send(res, 400, { error: "requestId required" });
      if (typeof b.input?.text !== "string" || !b.input.text.trim() || b.input.text.length > 100_000) return send(res, 400, { error: "input.text required" });
      const known = byRequest.get(b.requestId);
      if (known) return send(res, 202, { id: known, state: jobs.get(known).state });
      const id = crypto.randomUUID();
      const secs = Number.isFinite(b.deadlineSecs) && b.deadlineSecs > 0 ? b.deadlineSecs : 3600;
      jobs.set(id, { id, state: "queued", text: b.input.text, deadlineAt: Date.now() + secs * 1000 });
      byRequest.set(b.requestId, id);
      queue.push(id);
      pump();
      return send(res, 202, { id, state: "queued" });
    }
    if (m && req.method === "GET") {
      const j = jobs.get(m[1]);
      return j ? send(res, 200, view(j)) : send(res, 404, { error: "no such job" });
    }
    if (m && req.method === "DELETE") {
      const j = jobs.get(m[1]);
      if (!j) return send(res, 404, { error: "no such job" });
      if (j.state === "queued" || j.state === "running") {
        j.state = "cancelled";
        j.abort?.abort();
      }
      return send(res, 200, view(j));
    }
    return send(res, 405, { error: "method not allowed" });
  });
}

async function selftest() {
  const assert = (c, m) => {
    if (!c) throw new Error("selftest: " + m);
  };
  let calls = 0;
  const llama = http.createServer(async (req, res) => {
    let raw = "";
    for await (const c of req) raw += c;
    const b = JSON.parse(raw);
    calls++;
    assert(b.temperature === 0 && b.chat_template_kwargs.enable_thinking === false && b.response_format.json_schema.strict, "request shape");
    const out = { merchant: "X", purchasedAt: "2026-12-14", lines: [{ text: "MILK 3.49 F", name: "MILK", qty: 1, unitPrice: 3.49, total: 3.49 }, { text: "", name: "" }], subtotal: 3.49, total: "bad" };
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ choices: [{ message: { content: JSON.stringify(out) } }], usage: { completion_tokens: 10 } }));
  });
  await new Promise((r) => llama.listen(0, "127.0.0.1", r));
  const srv = makeServer({ token: "t0k", llamaUrl: "http://127.0.0.1:" + llama.address().port });
  await new Promise((r) => srv.listen(0, "127.0.0.1", r));
  const base = "http://127.0.0.1:" + srv.address().port;
  const call = (m, p, body, tok = "t0k") => fetch(base + p, { method: m, headers: { authorization: "Bearer " + tok, "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  assert((await fetch(base + "/v1/health")).status === 200, "health");
  assert((await call("POST", "/v1/jobs", { kind: "receipt_extract", requestId: "r", input: { text: "x" } }, "wrong")).status === 401, "401");
  assert((await call("POST", "/v1/jobs", { kind: "nope", requestId: "r", input: { text: "x" } })).status === 400, "kind");
  const a = await (await call("POST", "/v1/jobs", { kind: "receipt_extract", requestId: "r1", input: { text: "MILK 3.49 F" }, deadlineSecs: 60 })).json();
  const b = await (await call("POST", "/v1/jobs", { kind: "receipt_extract", requestId: "r1", input: { text: "MILK 3.49 F" } })).json();
  assert(a.id === b.id && a.state === "queued", "same requestId, same job");
  let v;
  for (let i = 0; i < 50; i++) {
    v = await (await call("GET", "/v1/jobs/" + a.id)).json();
    if (v.state === "done") break;
    await new Promise((r) => setTimeout(r, 20));
  }
  assert(v.state === "done" && calls === 1, "done once");
  assert(v.result.lines.length === 1 && v.result.total === null && v.result.subtotal === 3.49 && v.result.purchasedAt === "2026-12-14", "shaped");
  const c = await (await call("POST", "/v1/jobs", { kind: "receipt_extract", requestId: "r2", input: { text: "EGGS 2.00" } })).json();
  const d = await (await call("DELETE", "/v1/jobs/" + c.id)).json();
  assert(["cancelled", "done"].includes(d.state), "cancel");
  assert((await call("GET", "/v1/jobs/nope")).status === 404, "404");
  srv.close();
  llama.close();
  console.log("selftest ok");
}

if (SELFTEST) {
  selftest().then(() => process.exit(0), (e) => (console.error(e.message), process.exit(1)));
} else if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const tf = process.env.JOBS_TOKEN_FILE;
  if (!tf) {
    console.error("JOBS_TOKEN_FILE is required");
    process.exit(2);
  }
  const token = fs.readFileSync(tf, "utf8").trim();
  if (!token) {
    console.error("token file is empty");
    process.exit(2);
  }
  const srv = makeServer({ token, llamaUrl: process.env.LLAMA_URL || "http://127.0.0.1:18110", log: (m) => console.log(m) });
  srv.listen(Number(process.env.JOBS_PORT || 8710), process.env.JOBS_HOST || "127.0.0.1", () => console.log("jobs-shim listening"));
}
