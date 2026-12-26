// Small pure pieces of the thread's wording: times, days, the lead sentence, and what came of an ask. No DOM.
import type { Exchange, Msg } from "./chats";
import { plain } from "./markdown";
import { allDone, summary } from "./results";

/** "7:41": the hour and minute, with no AM or PM. */
export const clock = (at: number): string =>
  new Intl.DateTimeFormat([], { hour: "numeric", minute: "2-digit" })
    .formatToParts(at)
    .filter((p) => p.type !== "dayPeriod")
    .map((p) => p.value)
    .join("")
    .trim();

export const sameDay = (a: number, b: number): boolean => new Date(a).toDateString() === new Date(b).toDateString();

/** "Today", else "Tuesday, December 22" (with the year when it isn't this one). */
export function dayName(at: number, now = Date.now()): string {
  if (sameDay(at, now)) return "Today";
  const d = new Date(at);
  const part = (o: Intl.DateTimeFormatOptions): string => d.toLocaleDateString("en", o);
  const year = d.getFullYear() === new Date(now).getFullYear() ? "" : ", " + d.getFullYear();
  return `${part({ weekday: "long" })}, ${part({ month: "long" })} ${d.getDate()}${year}`;
}

/** A prose answer's first sentence, set larger when there's more under it. null when the answer is all one thing. */
export function splitLead(text: string, more = false): { lead: string; rest: string } | null {
  if (/^\s*([-*+#>|`]|\d+[.)]\s)/.test(text)) return null;
  const at = /^([^\n]{1,110}?[.!?])(?:[ \t]+|\s*\n\s*)(?=["'(*_]?[\p{Lu}\p{N}-])/u.exec(text);
  if (at) return { lead: at[1]!, rest: text.slice(at[0].length) };
  return more && text.length <= 110 && !text.includes("\n") ? { lead: text, rest: "" } : null;
}

export const replies = (e: Exchange): Msg[] => [e, ...e.conts].map((t) => t.reply).filter((r): r is Msg => !!r);
export const lastReply = (e: Exchange): Msg | undefined => (e.conts.at(-1) ?? e).reply;

/** A held question still waiting for a Yes or No. */
export const asking = (m: Msg, now = Date.now()): boolean => !!m.confirm && !m.confirm.answer && !(m.confirm.expiresAt && Date.parse(m.confirm.expiresAt) <= now);
export const picking = (m: Msg): boolean => m.status === "done" && !!m.choices?.length && !m.chosen;
export const failed = (m: Msg | undefined): boolean => !m || m.status === "error" || m.status === "cut" || m.status === "stopped";

/** The rows name the choices, so the question needn't list them again. */
export const briefly = (text: string): string => text.replace(/^Which one did you mean:[^\n]*\?$/, "Which one?");

/** The pen tick on the ask: simply done. Never for a question, a failure, a part of it, or a server that can't say. */
export function ticked(e: Exchange): boolean {
  const all = replies(e);
  const last = lastReply(e);
  if (!last || last.status !== "done" || last.offer || asking(last) || picking(last) || !!last.confirm?.answer) return false;
  // The server's own verdict, when it gives one: anything but "done" (a question, a part, a failure) gets no tick.
  if (last.outcome && last.outcome !== "done") return false;
  const results = all.flatMap((m) => m.results ?? []);
  if (results.length) return allDone(results);
  // Done with no rows to show for it (something a connection did).
  return last.outcome === "done" && last.changed === true;
}

/** What came of an ask, in a few words, for the Earlier list. */
export function outcomeOf(e: Exchange): string {
  const last = lastReply(e);
  if (!last) return "No answer";
  if (last.status === "waiting" || last.status === "streaming") return "Working on it";
  if (last.status === "stopped") return "Stopped";
  if (failed(last)) return last.refused ? plain(last.text).split("\n")[0]!.replace(/\.$/, "") : "Lost the connection";
  if (asking(last)) return "Waiting for you";
  if (last.confirm?.answer === "expired") return "Not done";
  const found = summary(replies(e).flatMap((m) => m.results ?? []));
  const said = briefly(plain(last.text).split("\n")[0]!);
  const words = found || (splitLead(said)?.lead ?? said) || last.confirm?.question || "";
  return words.replace(/\.$/, "");
}
