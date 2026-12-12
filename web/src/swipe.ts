// Rows slide left to show their actions; a long press opens the details.
import { button, el } from "./dom";

export interface SwipeAction {
  label: string;
  act: () => void;
  cls?: string;
}

let openRow: HTMLElement | null = null;
let dragging = false;
let pressing = false;
/** When the last swipe let go: the click that follows a drag is not a press on what it revealed. */
let releasedAt = 0;

/** A finger is on a row, so nothing should redraw under it. */
export const busy = (): boolean => dragging || pressing;

function slide(li: HTMLElement, x: number): void {
  const body = li.querySelector<HTMLElement>(".body");
  if (body) body.style.transform = x ? `translateX(${x}px)` : "";
  li.classList.toggle("swiped", x !== 0);
}

export function closeOpen(): void {
  if (openRow) slide(openRow, 0);
  openRow = null;
}

addEventListener("pointerdown", (event) => {
  if (openRow && !openRow.contains(event.target as Node)) closeOpen();
});

/** Swipe left past the actions to run the last one (Remove) straight away. */
export function swipeable(li: HTMLLIElement, body: HTMLElement, actions: SwipeAction[], hold?: () => void): void {
  const press = (a: SwipeAction) => (): void => {
    if (Date.now() - releasedAt < 300) return;
    closeOpen();
    a.act();
  };
  const tray = el("div", { className: "tray" }, ...actions.map((a) => button("swipe " + (a.cls ?? ""), press(a), a.label)));
  if (actions.length) li.prepend(tray);
  let swallow = false;
  // A swipe or a long press is not also a tap; a tap on an open row just closes it.
  body.addEventListener(
    "click",
    (event) => {
      if (!swallow && li !== openRow) return;
      event.stopImmediatePropagation();
      if (li === openRow) closeOpen();
      swallow = false;
    },
    true,
  );
  li.onpointerdown = (down) => {
    if (down.button !== 0 || (down.target as Element).closest(".tray")) return;
    swallow = false;
    const width = actions.length * 76; // the buttons' width in style.css
    const start = li === openRow ? -width : 0;
    let mode: "maybe" | "swipe" | "scroll" = "maybe";
    let x = start;
    pressing = true;
    const timer = hold
      ? window.setTimeout(() => {
          if (!li.isConnected || mode !== "maybe") return;
          mode = "scroll";
          swallow = true;
          hold();
        }, 450)
      : 0;
    // Followed on the window, not the row: if the page shifts under the finger (the
    // keyboard closing, say) the moves still count and a swipe never turns into a hold.
    const onMove = (move: PointerEvent): void => {
      if (move.pointerId !== down.pointerId) return;
      const dx = move.clientX - down.clientX;
      const dy = move.clientY - down.clientY;
      if (mode === "maybe" && Math.abs(dy) > 8) {
        mode = "scroll";
        clearTimeout(timer);
      } else if (mode === "maybe" && Math.abs(dx) > 8 && actions.length) {
        mode = "swipe";
        clearTimeout(timer);
        dragging = swallow = true;
        li.setPointerCapture(down.pointerId);
        body.style.transition = "none";
      }
      if (mode !== "swipe") return;
      x = Math.min(0, start + dx);
      body.style.transform = `translateX(${x}px)`;
      li.classList.toggle("far", -x > li.offsetWidth * 0.55);
    };
    const onEnd = (end: PointerEvent): void => {
      if (end.pointerId !== down.pointerId) return;
      clearTimeout(timer);
      pressing = false;
      removeEventListener("pointermove", onMove);
      removeEventListener("pointerup", onEnd);
      removeEventListener("pointercancel", onEnd);
      if (mode !== "swipe") return;
      dragging = false;
      releasedAt = Date.now();
      body.style.transition = "";
      li.classList.remove("far");
      const last = actions[actions.length - 1];
      if (last && -x > li.offsetWidth * 0.55) {
        slide(li, -li.offsetWidth);
        openRow = null;
        setTimeout(last.act, 160);
      } else if (-x > width / 2) {
        if (openRow !== li) closeOpen();
        slide(li, -width);
        openRow = li;
      } else {
        slide(li, 0);
        if (openRow === li) openRow = null;
      }
    };
    addEventListener("pointermove", onMove);
    addEventListener("pointerup", onEnd);
    addEventListener("pointercancel", onEnd);
  };
}
