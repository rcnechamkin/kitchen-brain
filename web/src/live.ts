// What changed, for someone listening rather than looking. One quiet line, written only when something happens. An open
// sheet makes the rest of the page unreadable, so the line moves inside it.
import { el } from "./dom";

const line = el("p", { className: "sr", role: "status" });

export function speak(words: string): void {
  if (!document.querySelector) return;
  const host = document.querySelector("dialog[open]") ?? document.body;
  if (line.parentElement !== host) host.append(line);
  line.textContent = "";
  setTimeout(() => (line.textContent = words), 60); // the same words twice are read twice
}
