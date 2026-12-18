// A small stand-in for Kitchen Brain's phone API, with the faults a phone meets: no signal,
// a request that arrives but whose answer is lost, a 5xx, the household key. It keeps just
// enough state (lists, lines, pantry, a history of real stock changes) to show what a replayed
// queue does. The real server's own races are tested in tests/resilience.rs.
import type { Entry, ListSummary, Staple } from "../../src/types.ts";

export interface Req {
  method: string;
  path: string;
  body: any;
  who: string;
  key: string | null;
  /** X-Request-Id, when the phone sent one. */
  rid?: string;
}
export type Fault = { when: (r: Req) => boolean; kind: "drop-before" | "drop-after" | "status" | "hang"; status?: number; times?: number };

let seq = 0;
const uid = (p: string) => `${p}-${++seq}`;

export class FakeServer {
  lists: ListSummary[] = [
    { id: "fm", name: "Fred Meyer", main: true },
    { id: "costco", name: "Costco" },
  ];
  entries: Record<string, Entry[]> = { fm: [], costco: [] };
  pantry: Staple[] = [];
  /** Real stock changes only, like item_events: "BOUGHT Milk", "OUT Milk". */
  history: string[] = [];
  /** Every request that reached the server (not those dropped before it). */
  seen: Req[] = [];
  /** Every request the phone tried, reached or not. */
  tried: Req[] = [];
  offline = false;
  requiredKey: string | null = null;
  faults: Fault[] = [];
  recipes: string[] = [];

  constructor() {
    const staple = (name: string, state: Staple["state"]): Staple => ({ id: uid("item"), name, aisle: "Other", aislePos: 1, state, staple: true, usualQuantity: 1 });
    this.pantry = [staple("Milk", "STOCKED"), staple("Eggs", "STOCKED"), staple("Bread", "STOCKED")];
  }

  install(): void {
    (globalThis as any).fetch = (url: string, init: RequestInit = {}) => this.fetch(url, init);
  }

  line(listId: string, name: string, more: Partial<Entry> = {}): Entry {
    const item = this.pantry.find((s) => s.name.toLowerCase() === name.toLowerCase());
    const e: Entry = { id: uid("e"), itemId: item?.id ?? uid("item"), name, quantity: 1, checked: false, aisle: "Other", aislePos: 1, ...more };
    (this.entries[listId] ??= []).push(e);
    return e;
  }

  /** What another phone does: straight at the API, with its own name. */
  other(method: string, path: string, body?: unknown, who = "Sam"): { status: number; body: any } {
    return this.handle({ method, path, body, who, key: this.requiredKey });
  }

  open(listId: string): string[] {
    return (this.entries[listId] ?? []).filter((e) => !e.checked).map((e) => e.name);
  }

  private async fetch(url: string, init: RequestInit): Promise<Response> {
    const headers = (init.headers ?? {}) as Record<string, string>;
    const req: Req = {
      method: (init.method ?? "GET").toUpperCase(),
      path: String(url).replace("/api/v1", ""),
      body: init.body ? JSON.parse(String(init.body)) : undefined,
      who: decodeURIComponent(headers["X-Who"] ?? ""),
      key: headers["X-API-Key"] ?? null,
      rid: headers["X-Request-Id"],
    };
    this.tried.push(req);
    if (this.offline) throw new TypeError("Failed to fetch");
    const fault = this.faults.find((f) => f.when(req));
    if (fault) {
      fault.times = (fault.times ?? 1) - 1;
      if (fault.times <= 0) this.faults.splice(this.faults.indexOf(fault), 1);
      if (fault.kind === "drop-before") throw new TypeError("Failed to fetch");
      if (fault.kind === "hang") {
        // The connection never answers; only the phone giving up (its abort signal) ends it.
        const signal = init.signal as AbortSignal | undefined;
        return new Promise<Response>((_, reject) => signal?.addEventListener("abort", () => reject(new DOMException("The operation was aborted.", "AbortError"))));
      }
      if (fault.kind === "status") return respond(fault.status ?? 503, { detail: "boom" });
      this.handle(req); // applied, but the phone never hears
      throw new TypeError("Failed to fetch");
    }
    const r = this.handle(req);
    return respond(r.status, r.body);
  }

  /** Answers kept by request id, like the server's `applied_requests`: the same id gets the first answer again. */
  private kept = new Map<string, { status: number; body: any }>();

  handle(req: Req): { status: number; body: any } {
    if (req.rid && req.method !== "GET") {
      const first = this.kept.get(req.rid);
      if (first) return first;
      const r = this.handle1(req);
      if (r.status < 300) this.kept.set(req.rid, r);
      return r;
    }
    return this.handle1(req);
  }

  private handle1(req: Req): { status: number; body: any } {
    if (this.requiredKey !== null && req.key !== this.requiredKey) return { status: 401, body: { detail: "bad api key" } };
    this.seen.push(req);
    const { method, path, body } = req;
    const m = (re: RegExp) => re.exec(path.split("?")[0]!);
    let p: RegExpExecArray | null;
    if (method === "GET") {
      if (path === "/lists") return ok(this.lists);
      if ((p = m(/^\/lists\/([^/]+)$/))) {
        const l = this.lists.find((x) => x.id === p![1]);
        return l ? ok({ id: l.id, name: l.name, items: this.entries[l.id] ?? [] }) : no(404, "no such list");
      }
      if (path === "/stock") return ok(this.pantry);
      if (["/stats", "/aisles", "/categories", "/sets", "/shopping"].includes(path)) return ok([]);
      if (path === "/rhythm") return ok({ trips4w: 0, usualDay: null, lastTrip: null });
      if (path.startsWith("/tonight")) return ok({ day: "2026-12-18", pick: null, canMake: [] });
    }
    if (method === "POST" && (p = m(/^\/lists\/([^/]+)\/items$/))) {
      const list = p[1]!;
      const have = (this.entries[list] ?? []).find((e) => !e.checked && e.name.toLowerCase() === String(body.item).toLowerCase());
      const name = this.lists.find((l) => l.id === list)?.name ?? "";
      if (have) return ok({ result: "already_on_list", list: name, item: have, known: true });
      const e = this.line(list, String(body.item).charAt(0).toUpperCase() + String(body.item).slice(1), { quantity: body.quantity ?? 1, addedBy: req.who });
      this.history.push("OUT " + e.name);
      return ok({ result: "added", list: name, item: e, known: true });
    }
    if ((p = m(/^\/entries\/([^/]+)$/))) {
      const all = Object.values(this.entries).flat();
      const e = all.find((x) => x.id === p![1]);
      if (!e) return no(404, "no such entry");
      if (method === "DELETE") {
        for (const k of Object.keys(this.entries)) this.entries[k] = this.entries[k]!.filter((x) => x !== e);
        return ok({ ok: true });
      }
      if (method === "PATCH") {
        if (body.checked !== undefined && body.checked !== e.checked) {
          e.checked = body.checked;
          e.checkedBy = body.checked ? req.who : "";
          this.history.push((body.checked ? "BOUGHT " : "UNDO ") + e.name);
        }
        if (body.quantity !== undefined) e.quantity = body.quantity;
        return ok({ ok: true });
      }
    }
    if (method === "POST" && (p = m(/^\/stock\/([^/]+)$/))) {
      const s = this.pantry.find((x) => x.id === p![1]);
      if (!s) return no(404, "no such item");
      if (body.state === "OUT") {
        if (s.state !== "OUT") this.history.push("OUT " + s.name);
        s.state = "OUT";
        const main = this.lists.find((l) => l.main)!.id;
        if (!this.open(main).includes(s.name)) this.line(main, s.name);
      } else if (body.state === "BOUGHT") {
        this.history.push("BOUGHT " + s.name);
        s.state = "STOCKED";
      } else {
        s.state = body.state;
      }
      return ok({ ok: true });
    }
    if (method === "POST" && path === "/recipes") {
      if (this.recipes.includes(body.name)) return no(422, "a recipe with that name already exists");
      this.recipes.push(body.name);
      return ok({ id: uid("recipe"), ...body });
    }
    return no(404, "unhandled " + method + " " + path);
  }
}

const ok = (body: unknown) => ({ status: 200, body });
const no = (status: number, detail: string) => ({ status, body: { detail } });
const respond = (status: number, body: unknown): Response => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
