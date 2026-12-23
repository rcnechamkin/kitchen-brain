// Earlier and Settings: a screen of their own inside the Gemmy place, with Close (or Back) at the top left and the tab
// bar still under it. No drawing here: render.ts puts the title in the header and the body where the chat was.

export interface Panel {
  title: string;
  /** "Close" from the thread, "Back" from a screen inside another. */
  back: "Close" | "Back";
  goBack: () => void;
  body: HTMLElement;
  /** The word at the top right ("New chat"). */
  action?: { label: string; act: () => void };
}

let on: Panel | null = null;
let redraw: () => void = () => {};
/** Bumped on every change, so render() knows to redraw. */
export const panels = { rev: 0 };

export function onPanel(fn: () => void): void {
  redraw = fn;
}

export const panel = (): Panel | null => on;

export function openPanel(next: Panel): Panel {
  on = next;
  panels.rev++;
  redraw();
  return next;
}

export function closePanel(): void {
  if (!on) return;
  on = null;
  panels.rev++;
  redraw();
}

/** Is this still the screen on show? For parts that answer late. */
export const showingPanel = (p: Panel): boolean => on === p;
