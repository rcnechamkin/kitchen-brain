// The window that slides up from the bottom to talk to Gemmy, over whatever's on screen. The + opens it empty; once
// something's been said it shows the answer. The whole conversation is the Gemmy place.
let redraw: () => void = () => {};
export const talk = {
  open: false,
  /** Just opened to ask: only the box, not the last answer. */
  fresh: false,
  rev: 0,
};

export function onTalk(fn: () => void): void {
  redraw = fn;
}

function set(open: boolean, fresh: boolean): void {
  if (talk.open === open && talk.fresh === fresh) return;
  Object.assign(talk, { open, fresh });
  talk.rev++;
  redraw();
}
export const openTalk = (fresh = false): void => set(true, fresh);
export const closeTalk = (): void => set(false, false);
