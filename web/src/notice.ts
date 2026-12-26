// The one floating message: what just happened, and a way to take it back.
import { state } from "./state";

let timer = 0;
let pending: (() => void) | undefined;
let redraw: () => void = () => {};

export function onNotice(fn: () => void): void {
  redraw = fn;
}

/** Whatever was waiting on the last message (a cleared cart, say) happens now. */
export function settle(): void {
  clearTimeout(timer);
  const run = pending;
  pending = undefined;
  state.notice = null;
  run?.();
}

/**
 * Show `text` for a few seconds. `undo` takes the change back; `then` runs once the
 * message goes without being undone (for changes that wait until then to be sent).
 */
export function notify(text: string, undo?: () => void, then?: () => void, label = "Undo", more?: { label: string; act: () => void }): void {
  settle();
  pending = then;
  state.notice = {
    text,
    label,
    more: more
      ? {
          label: more.label,
          act: () => {
            clearTimeout(timer);
            pending = undefined;
            state.notice = null;
            more.act();
            redraw();
          },
        }
      : undefined,
    undo: undo
      ? () => {
          clearTimeout(timer);
          pending = undefined;
          state.notice = null;
          undo();
          redraw();
        }
      : undefined,
  };
  const over = (): void => {
    // Someone's on its button (a keyboard, VoiceOver): it waits.
    if (undo && document.getElementById?.("notice")?.contains(document.activeElement)) return void (timer = window.setTimeout(over, 2000));
    settle();
    redraw();
  };
  timer = window.setTimeout(over, undo ? 8000 : 4000);
  redraw();
}

// Leaving the app is as good as the message running out.
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden" && pending) settle();
});
