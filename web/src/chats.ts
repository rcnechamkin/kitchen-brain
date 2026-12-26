// The conversations with Gemmy this phone keeps: a list of chats, newest first, in localStorage and nowhere else.
// No DOM and no network here, so the keeping, the capping and the move from the old single conversation can be tested.
// `who: "kern"` is Gemmy's internal name, as in every saved message since the first version: never show it.

import type { Result } from "./results";

export interface Confirmation {
  token: string;
  /** Written by the server from the held call's arguments, never by the model. */
  question: string;
  expiresAt?: string;
  answer?: "yes" | "no" | "expired";
  /** What the two buttons say, when the server names the act. */
  yes?: string;
  no?: string;
}

export interface Source {
  kind: "web" | "document";
  title: string;
  /** Where in a document ("Error codes"). */
  locator?: string;
  /** Web only: already checked to be http or https. */
  url?: string;
}

export interface Choice {
  label: string;
  send: string;
  /** "Denis Villeneuve. Not on Avrana" */
  detail?: string;
}

/** Something lasting the person said. Gemmy asks before it's kept. */
export interface Keep {
  text: string;
  kind: string;
  /** What it would take the place of. */
  replaces?: { id: string; text: string };
  answer?: "yes" | "no";
  failed?: boolean;
}

export interface Msg {
  id: string;
  who: "me" | "kern";
  text: string;
  at: number;
  /** Gemmy's only: on its way, finished, failed (the text says why), cut off (the text is what arrived) or stopped by the person. */
  status?: "waiting" | "streaming" | "done" | "error" | "cut" | "stopped";
  mode?: string;
  degraded?: string[];
  confirm?: Confirmation;
  sources?: Source[];
  choices?: Choice[];
  /** The person's own assistant account couldn't answer: the paid API can be asked instead. */
  offer?: boolean;
  /** What it's doing right now, from a `status` event ("Checking Avrana"). Never saved. */
  doing?: string;
  /** Yours only. The same id again gets the server's first answer back and runs nothing twice. */
  turnId?: string;
  /** Yours only: this message was a Yes / No to a held write. */
  answered?: { token: string; answer: "yes" | "no" };
  /** Yours only: not a new ask but the answer to a question under this one (its message id). Drawn there, with no band. */
  cont?: string;
  /** Gemmy's only: what the turn did or found (results.ts). */
  results?: Result[];
  /** Gemmy's only: how the turn went, in the server's one word: done, partial, failed, asked or answered. */
  outcome?: string;
  /** Gemmy's only: "Want me to remember that?" */
  keep?: Keep;
  /** Gemmy's only: whether this turn changed something. Absent = the server didn't say, so assume it may have. */
  changed?: boolean;
  /** The choice that was tapped. */
  chosen?: Choice;
  /** Steps crossed off, by number from 0. Kept on this phone only. */
  done?: number[];
  /** A Check found no record of the ask: whether it happened can't be known. */
  unknown?: boolean;
  /** An error the server answered before running anything: trying again can't do anything twice. */
  refused?: boolean;
}

export interface Chat {
  /** The conversation id Gemmy knows it by. */
  id: string;
  title: string;
  /** Named by hand (an older app let you). */
  named?: boolean;
  /** Started by itself after a quiet spell: the chat whose last exchange still shows above it. */
  after?: string;
  at: number;
  messages: Msg[];
}

/** A chat starts itself after a quiet spell, so there are many short ones. The size cap does the real work. */
export const MAX_CHATS = 200;
export const MAX_MESSAGES = 200;
/** Characters of JSON. Phones allow about 5 MB for everything the app keeps; the lists need their share. */
export const MAX_SIZE = 1_200_000;

const KEY = "k2:gemmyChats";
const OPEN = "k2:gemmyChat";

/** A random id that works without HTTPS (crypto.randomUUID needs a secure page). */
export function newId(): string {
  const b = crypto.getRandomValues(new Uint8Array(16));
  b[6] = (b[6]! & 0x0f) | 0x40;
  b[8] = (b[8]! & 0x3f) | 0x80;
  const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

function read<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw === null ? fallback : ((JSON.parse(raw) as T) ?? fallback);
  } catch {
    return fallback;
  }
}

/** A chat's name from its first message: its first line, cut at a word. */
export function titleOf(text: string): string {
  const line = text.trim().split("\n")[0]!.replace(/\s+/g, " ").trim();
  if (line.length <= 48) return line || "New chat";
  const cut = line.slice(0, 48);
  const space = cut.lastIndexOf(" ");
  return (space > 24 ? cut.slice(0, space) : cut) + "…";
}

const usable = (m: unknown): m is Msg => {
  const x = m as Msg | null;
  return !!x && typeof x === "object" && (x.who === "me" || x.who === "kern") && typeof x.text === "string" && typeof x.id === "string";
};

/** What's saved. With nothing saved yet, the one conversation of the "Kern" days (k2:kernChat) is the first chat. */
export function loadChats(): { chats: Chat[]; open: string } {
  const saved = read<Chat[] | null>(KEY, null);
  if (Array.isArray(saved)) {
    const chats = saved.filter((c) => c && typeof c.id === "string" && Array.isArray(c.messages));
    const open = read<string>(OPEN, "");
    return { chats, open: chats.some((c) => c.id === open) ? open : "" };
  }
  const old = read<unknown[]>("k2:kernChat", []);
  const messages = Array.isArray(old) ? old.filter(usable) : [];
  if (!messages.length) return { chats: [], open: "" };
  const id = read<string>("k2:kernConversation", "") || newId();
  const first = messages.find((m) => m.who === "me") ?? messages[0]!;
  return { chats: [{ id, title: titleOf(first.text), at: messages[messages.length - 1]!.at || 0, messages }], open: id };
}

export interface Turn {
  mine: Msg;
  reply?: Msg;
}

/** One ask and everything under it: its reply, then any answers to Gemmy's questions about it. */
export interface Exchange extends Turn {
  conts: Turn[];
}

export function exchanges(messages: Msg[]): Exchange[] {
  const out: Exchange[] = [];
  for (let i = 0; i < messages.length; i++) {
    const mine = messages[i]!;
    if (mine.who !== "me") continue;
    const reply = messages[i + 1]?.who === "kern" ? messages[i + 1] : undefined;
    // An older app wrote a Yes / No as a message of its own: it belongs to the question above it.
    const under = mine.cont ? out.find((e) => e.mine.id === mine.cont) : mine.answered ? out.at(-1) : undefined;
    if (under) under.conts.push({ mine, reply });
    else out.push({ mine, reply, conts: [] });
  }
  return out;
}

/** Keep within the caps: the oldest chats go first, never one in `keep` (open, or with a reply on its way). */
export function trim(chats: Chat[], keep: ReadonlySet<string>, size = MAX_SIZE): Chat[] {
  const out = [...chats].sort((a, b) => b.at - a.at);
  for (const c of out) if (c.messages.length > MAX_MESSAGES) c.messages = c.messages.slice(-MAX_MESSAGES);
  const oldest = (): number => out.findLastIndex((c) => !keep.has(c.id));
  while (out.length > MAX_CHATS && oldest() >= 0) out.splice(oldest(), 1);
  const lengths = new Map(out.map((c) => [c.id, JSON.stringify(c).length]));
  let total = [...lengths.values()].reduce((a, b) => a + b, 0);
  while (total > size) {
    const at = oldest();
    if (at < 0) break;
    total -= lengths.get(out[at]!.id)!;
    out.splice(at, 1);
  }
  return out;
}

/** A reply still on its way when the app closes was cut off, as far as the next opening can tell. */
const settled = (m: Msg): Msg => (m.status === "waiting" || m.status === "streaming" ? { ...m, status: "cut", doing: undefined } : m);

/** Save them. The "Kern" days' copy is left alone, so going back to that app still finds it. Returns what was kept. */
export function saveChats(chats: Chat[], open: string, keep: ReadonlySet<string>): Chat[] {
  let size = MAX_SIZE;
  let kept = trim(chats, keep, size);
  for (;;) {
    try {
      localStorage.setItem(KEY, JSON.stringify(kept.map((c) => ({ ...c, messages: c.messages.map(settled) }))));
      localStorage.setItem(OPEN, JSON.stringify(open));
      return kept;
    } catch {
      // The phone's storage is full: half as much of it, or none of it saved.
      size /= 2;
      if (size < 20_000) return kept;
      kept = trim(kept, keep, size);
    }
  }
}
