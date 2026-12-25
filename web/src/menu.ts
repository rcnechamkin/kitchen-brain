// A row's other actions live behind its "···" button, in a small menu beside it.
// A long press on the row still opens its details.
import { button, el } from "./dom";

export interface MenuAction {
  label: string;
  act: () => void;
  cls?: string;
  /** For a choice of one (a sort order): whether this is the current one. */
  on?: boolean;
}

let pressing = false;
let open: { menu: HTMLElement; anchor: HTMLElement } | null = null;

/** A finger is on a row or a menu is up, so nothing should redraw under it. */
export const busy = (): boolean => pressing || !!open;

const still = matchMedia("(prefers-reduced-motion: reduce)");

export function closeMenu(focusBack = false): void {
  if (!open) return;
  const { menu, anchor } = open;
  open = null;
  anchor.ariaExpanded = "false";
  removeEventListener("pointerdown", outside, true);
  removeEventListener("scroll", dismiss, true);
  removeEventListener("resize", dismiss);
  removeEventListener("keydown", keys, true);
  if (focusBack && anchor.isConnected) anchor.focus();
  if (still.matches) return menu.remove();
  menu.animate([{}, { opacity: 0 }], { duration: 120, easing: "cubic-bezier(.23, 1, .32, 1)" }).finished.then(() => menu.remove(), () => menu.remove());
}

/** The page moved under the menu (not the letter bar sliding to keep up). */
const dismiss = (event: Event): void => {
  if (event.type === "resize" || ["view", "answerbody", "sheet"].includes((event.target as HTMLElement).id)) closeMenu();
};

function outside(event: PointerEvent): void {
  if (!open) return;
  const target = event.target as Node;
  if (open.menu.contains(target)) return;
  // A tap outside only closes the menu: it doesn't also tick a row or reopen the ···.
  const swallow = (click: Event): void => {
    click.stopImmediatePropagation();
    click.preventDefault();
  };
  addEventListener("click", swallow, { capture: true, once: true });
  setTimeout(() => removeEventListener("click", swallow, { capture: true }), 600);
  closeMenu();
}

function keys(event: KeyboardEvent): void {
  if (!open) return;
  const items = [...open.menu.querySelectorAll<HTMLButtonElement>("button")];
  const at = items.indexOf(document.activeElement as HTMLButtonElement);
  if (event.key === "Escape") {
    event.preventDefault();
    closeMenu(true);
  } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault();
    const step = event.key === "ArrowDown" ? 1 : -1;
    items[(at + step + items.length) % items.length]?.focus();
  } else if (event.key === "Tab") closeMenu();
}

/** Show `actions` in a menu hanging off `anchor` (below it, or above when there's no room). */
export function openMenu(anchor: HTMLElement, actions: MenuAction[], label = "Actions"): void {
  closeMenu();
  const choosing = actions.some((a) => a.on !== undefined);
  const items = actions.map((a) => {
    const item = button("item " + (a.cls ?? ""), () => {
      closeMenu(true);
      a.act();
    }, a.label);
    item.role = choosing ? "menuitemradio" : "menuitem";
    if (choosing) item.ariaChecked = String(!!a.on);
    return item;
  });
  const menu = el("div", { className: "menu", role: "menu", ariaLabel: label }, ...items);
  (anchor.closest("dialog") ?? document.body).append(menu); // a sheet makes everything outside it untouchable
  const at = anchor.getBoundingClientRect();
  const room = innerHeight - at.bottom;
  const up = room < menu.offsetHeight + 80 && at.top > room;
  // Hang it from whichever edge of the anchor is nearer the middle, so it stays on screen.
  const fromLeft = at.left + at.width / 2 < innerWidth / 2;
  if (fromLeft) menu.style.left = Math.max(8, at.left) + "px";
  else menu.style.right = Math.max(8, innerWidth - at.right) + "px";
  if (up) menu.style.bottom = innerHeight - at.top + 4 + "px";
  else menu.style.top = at.bottom + 4 + "px";
  menu.style.transformOrigin = (up ? "bottom " : "top ") + (fromLeft ? "left" : "right");
  if (!still.matches) menu.animate([{ opacity: 0, transform: "scale(.96)" }, {}], { duration: 160, easing: "cubic-bezier(.23, 1, .32, 1)" });
  open = { menu, anchor };
  anchor.ariaExpanded = "true";
  addEventListener("pointerdown", outside, true);
  addEventListener("scroll", dismiss, true);
  addEventListener("resize", dismiss);
  addEventListener("keydown", keys, true);
  (menu.querySelector<HTMLElement>('[aria-checked="true"]') ?? items[0])?.focus({ preventScroll: true });
}

const DOTS = '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="5.5" cy="12" r="1.5"/><circle cx="12" cy="12" r="1.5"/><circle cx="18.5" cy="12" r="1.5"/></svg>';

/** The ··· button at the end of a row. `actions` is asked for when it's tapped, so it's never stale. */
export function moreButton(name: string, actions: () => MenuAction[]): HTMLButtonElement {
  const more = el("button", { type: "button", className: "more", innerHTML: DOTS, ariaLabel: "More for " + name, ariaHasPopup: "menu", ariaExpanded: "false" });
  more.onclick = () => openMenu(more, actions(), name);
  return more;
}

/** Hold a row for its details. A hold is not also a tap. */
export function holdable(body: HTMLElement, hold: () => void): void {
  let swallow = false;
  body.addEventListener(
    "click",
    (event) => {
      if (!swallow) return;
      event.stopImmediatePropagation();
      swallow = false;
    },
    true,
  );
  body.addEventListener("contextmenu", (event) => event.preventDefault());
  body.addEventListener("pointerdown", (down) => {
    if (down.button !== 0) return;
    swallow = false;
    pressing = true;
    const timer = window.setTimeout(() => {
      if (!body.isConnected) return;
      swallow = true;
      done();
      hold();
    }, 450);
    // Followed on the window: if the page moves under the finger it's a scroll, not a hold.
    const onMove = (move: PointerEvent): void => {
      if (move.pointerId === down.pointerId && Math.hypot(move.clientX - down.clientX, move.clientY - down.clientY) > 8) done();
    };
    const done = (): void => {
      clearTimeout(timer);
      pressing = false;
      removeEventListener("pointermove", onMove);
      removeEventListener("pointerup", done);
      removeEventListener("pointercancel", done);
    };
    addEventListener("pointermove", onMove);
    addEventListener("pointerup", done);
    addEventListener("pointercancel", done);
  });
}
