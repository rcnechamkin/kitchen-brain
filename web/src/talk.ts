// Gemmy's answer sliding up over whatever's on screen. The whole conversation is the Gemmy place; this shows its newest ask.
let redraw: () => void = () => {};
export const talk = { open: false, rev: 0 };

export function onTalk(fn: () => void): void {
  redraw = fn;
}

function set(open: boolean): void {
  if (talk.open === open) return;
  talk.open = open;
  talk.rev++;
  redraw();
}
export const openTalk = (): void => set(true);
export const closeTalk = (): void => set(false);
