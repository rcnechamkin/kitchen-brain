// Pairing this phone with Gemmy: paste the code from the QR (or open the QR's link on this phone).
import { button, el } from "./dom";
import { inSafari, offered, pair } from "./kern";

// The screen redraws while a code is being typed (sync, the status check): hand back the same form, or the code is lost.
let made: { node: HTMLElement; for: string } | null = null;

export function pairingForm(): HTMLElement {
  const now = offered.code + "\n" + offered.said;
  if (made?.for !== now) made = { node: build(), for: now };
  return made.node;
}

function build(): HTMLElement {
  const code = el("input", { type: "password", placeholder: "Pairing code", autocomplete: "off", autocapitalize: "none", enterKeyHint: "done", ariaLabel: "Gemmy pairing code" });
  code.value = offered.code;
  const said = el("p", { className: "count", role: "status" }, offered.said);
  const go = el("button", { type: "submit", className: "wide accent" }, "Pair");
  const form = el("form", { className: "pairing" }, el("p", { className: "review" }, "Pair this phone with Gemmy."), el("div", { className: "newaisle" }, code), go, said);
  if (offered.code && inSafari()) {
    const copy = button("wide", () => {
      navigator.clipboard.writeText(offered.code).then(
        () => (said.textContent = "Copied. Open Kitchen from your Home Screen and paste it there."),
        () => {
          code.type = "text"; // a password box can't be copied by hand
          code.select();
          said.textContent = "Couldn't copy it. Copy it from the box.";
        },
      );
    }, "Copy for the Home Screen app");
    form.insertBefore(copy, go);
    go.textContent = "Pair Safari instead";
    go.className = "wide";
  }
  form.onsubmit = async (event) => {
    event.preventDefault();
    go.disabled = true;
    said.textContent = "Pairing…";
    const why = await pair(code.value);
    if (why === null) made = null; // paired: next time starts clean
    go.disabled = false;
    said.textContent = why ?? "";
  };
  return form;
}
