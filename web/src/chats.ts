// The conversations with Gemmy this phone keeps: a list of chats, newest first, in localStorage and nowhere else.
// No DOM and no network here, so the keeping, the capping and the move from the old single conversation can be tested.
// `who: "kern"` is Gemmy's internal name, as in every saved message since the first version: never show it.

export interface Confirmation {
  token: string;
  /** Written by the server from the held call's arguments, never by the model. */
  question: string;
  expiresAt?: string;
  answer?: "yes" | "no" | "expired";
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
}

export interface Chat {
  /** The conversation id Gemmy knows it by. */
  id: string;
  title: string;
  /** Named by hand, so the first message doesn't name it. */
  named?: boolean;
  at: number;
  messages: Msg[];
}

export const MAX_CHATS = 40;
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

/** What's saved. The one conversation of the "Kern" days (k2:kernChat) becomes the first chat, with its id, once. */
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

/** Save them, and drop the old copy once the new one is really there. Returns what was kept. */
export function saveChats(chats: Chat[], open: string, keep: ReadonlySet<string>): Chat[] {
  let size = MAX_SIZE;
  let kept = trim(chats, keep, size);
  for (;;) {
    try {
      localStorage.setItem(KEY, JSON.stringify(kept.map((c) => ({ ...c, messages: c.messages.map(settled) }))));
      localStorage.setItem(OPEN, JSON.stringify(open));
      localStorage.removeItem("k2:kernChat");
      localStorage.removeItem("k2:kernConversation");
      return kept;
    } catch {
      // The phone's storage is full: half as much of it, or none of it saved.
      size /= 2;
      if (size < 20_000) return kept;
      kept = trim(kept, keep, size);
    }
  }
}
