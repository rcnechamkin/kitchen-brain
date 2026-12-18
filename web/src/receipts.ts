// The receipt review: lines from a receipt that could not be matched with certainty. Nothing
// they say has changed the pantry yet. One line at a time: pick the item it is, or say it is
// not one of ours. The server remembers each answer (and settles the same line elsewhere), so
// after every answer the queue is read again.
import { api, HttpError } from "./api";
import { button, el } from "./dom";
import { notify } from "./notice";
import { facts, summary } from "./receipt-lines";
import { close, open } from "./sheet";
import { sync } from "./sync";

/** How many lines wait; 0 when the server cannot be asked (offline). */
export async function receiptsWaiting(): Promise<number> {
  try {
    return (await api.receiptReview()).total;
  } catch {
    return 0;
  }
}

/** `skipped`: lines passed over for now, which stay in the queue for next time. */
export async function openReceipts(back: () => void = close, skipped: Set<string> = new Set()): Promise<void> {
  let queue;
  try {
    queue = await api.receiptReview();
  } catch {
    return notify("Couldn't reach the server. Try again.");
  }
  const line = queue.lines.find((l) => !skipped.has(l.id));
  if (!line) {
    open("Receipts", el("p", { className: "review" }, queue.total ? "Nothing more for now." : "All checked."), button("link back", back, "Done"));
    void sync();
    return;
  }
  const answer = async (call: () => Promise<unknown>): Promise<void> => {
    try {
      await call();
      void openReceipts(back, skipped);
    } catch (e) {
      notify(e instanceof HttpError && e.status === 404 ? "That's gone." : "Couldn't save that. Try again.");
      void openReceipts(back, skipped);
    }
  };
  open(
    line.name,
    el("p", { className: "count" }, `${queue.total} waiting`),
    el("p", { className: "review" }, line.raw, el("br"), el("small", {}, facts(line))),
    el("p", { className: "lead" }, summary(line)),
    ...line.candidates.map((c) => button("wide accent", () => void answer(() => api.confirmReceiptLine(line.id, c.id)), c.name)),
    button("wide", () => void answer(() => api.ignoreReceiptLine(line.id)), "Not an item"),
    button("link back", () => (skipped.add(line.id), void openReceipts(back, skipped)), "Skip"),
  );
}
