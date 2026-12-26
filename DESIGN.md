# How Gemmy looks and talks

For anyone, person or program, changing what the phone app shows. `web/test/design.test.ts`, `palette.test.ts` and
`copy.test.ts` check the parts a machine can. The rest is on you: look at the screen you changed, on a phone, in light, dark
and Large text, next to the screens it sits between.

## What it's for

Two people, in a kitchen, a store or on the way past a screen on the wall. Hands are full, the light is bad, and they look
for a second. So:

1. **What needs you is the biggest thing on the page.** One thing is loudest. If two things shout, one is wrong.
2. **Say the thing, not a count of things.** "No eggs or coffee", not "2 items out".
3. **Nothing to say, nothing shown.** A quiet Home is mostly empty on purpose. No filler, tips or zeroes.
4. **The same thing looks the same everywhere.** Before you draw something, find where it's already drawn.
5. **A shape has to mean something.** If it could be taken away and nothing would be lost, take it away.

The look is called Signs: store signs and shelf labels, one typeface, ink on a plain ground.

## Forms

Each kind of thing has one form. Don't reuse a form for something else.

| Thing | Form |
| --- | --- |
| Late | A red block, the words as big as they fit |
| Within the hour | The same size in ink, no block |
| Timer | A block that empties |
| Dinner, a film | A length from now, ending at its time |
| Light | A well as full as the light is bright |
| What a dish is made of | A line under what's here, dots under what might be, a gap for what's missing |
| Aisle | Its sign on the left, its things on the right |
| Out, low, have | The less there is, the bigger the word |
| Anything else | A plain line of words, the part that matters in bold |

## Type

Archivo, and only Archivo. Three voices, set by class:

- `.sign`, narrow and heavy: what a thing is called. Titles, headings, reminders, aisles.
- `.num`, narrowest: times and amounts you read from across the room.
- `.bill`, wide and heavy: food and films.

Everything else is regular width. Never set the narrow voices smaller than `--text`.

| Size | rem | For |
| --- | --- | --- |
| `--tiny` | .8125 | A stamp: who and when, hours under the forecast. Never the only place something is said |
| `--small` | .9375 | The second line of a row, a note |
| `--text` | 1.0625 | Everything you read or press |
| `--lead` | 1.25 | Section headings, aisle signs, an answer's first line |
| `--head` | 1.5 | A thing on the list, a row that is a sign |
| `--title` | 2.125 | Sheet and page titles, the second loudest thing |
| `--big` | 2.75 | The name of a place, a sign that has company |
| `--huge` | 4.5 | One number or sign |

A sign with the page to itself fills the width (`clamp`). That's the only other size.

Weights: 400 to read, 700 to press or notice, 830 for signs. Line heights: .9 and 1 for signs, 1.15 for headings that wrap,
1.3 for lines, 1.5 for reading. Text is in rem so Large text grows all of it. Sentence case, never all caps.

## Space and line

- Gaps: 2, 4, 8, 12, 16, 20, 24, 32, 48, 64, 80. Closer means related: 4 inside a thing, 12 between things, 24 before a new part.
- One left edge, `--gutter`. Blocks of color run to the edge of the screen, words don't.
- 2px ink: under a heading, between parts, around something you press or type in.
- 1px `--line`: between rows of one part. None after the last.
- 6px in the food color: the line that joins a dish to what it's made of.
- Square corners, no shadows, no boxes inside boxes.

## Color

`web/src/palette.ts`, light and dark. A color is a kind of thing, never decoration.

- Red: late. Not delete, not errors.
- Teal: food. Blue: the TV. Yellow: a light that's on.
- Ink: everything else, buttons too. Gray (`--soft`): the second thing you read, never the first.
- Never orange. Words are at least 4.5:1, edges 3:1. Color is never the only sign: late also says when it was due.

## Parts

- **Place**: its name (`--big`) at the top, Home and Ask Gemmy along the bottom.
- **Sheet**: comes up from the bottom, title left, Close right (left over the chat, where the way out is). One job.
- **Page** (Gemmy settings and what's under it): an arrow at the top left, then the title.
- **Heading**: `h2`, or `h4` in a sheet. `--lead` sign, 2px rule, the same on every sheet and page. Not over a single row that explains itself.
- **Row**: name on the left in ink, value on the right in gray, 48px or more. An arrow at the end if it opens something.
  A checkbox if it switches something. No arrow and no box means it does what it says when pressed.
- **Checkbox**: one square, 28px, ink. The same on the list and in settings.
- **Box to type in**: 2px ink on `--card`, its name above, or in it when there's only one.
- **Buttons**: filled is the one thing you probably came to do, one per part, at the right of a pair. Outlined is
  anything else worth a button. Underlined words are for small things, leaving, and deleting. 56px tall, 44 at least for anything you press.
- **Nothing here**: one sentence where the first thing would be, on the left. A button if there's something to do.
- **Notice**: along the bottom, 4 seconds, 6 with Undo. The only thing that floats. Undo instead of "Are you sure?", except
  where there's no way back.

## Motion

Only as an answer to something you did, over in 0.3 seconds, one curve (`--out`), off under Reduce Motion. Pressing shows at
once. Nothing pulses, bounces, slides in on its own or types itself out. The skeleton on the very first load is the exception.

## Words

Say it the way you would across the kitchen. If you wouldn't say it out loud, don't write it.

- State first, then what to do. One sentence, two at most. Don't explain what the screen already shows.
- Say the real thing: "Library Lamp is at 30%", not "Library Lamp changed".
- Sentence case. A sentence has a full stop. Titles, buttons, labels and one-line notices don't.
- The assistant is Gemmy, never "Kern". Never name it as the one who added or ticked something.

| To | Say |
| --- | --- |
| Put on a list / take off | Add / Remove |
| Get rid of for good | Delete |
| Make Gemmy stop knowing | Forget |
| Join an outside service / leave | Connect / Disconnect |
| Join this phone to Gemmy / leave | Pair, or Sign in with Avrana / Unpair |
| Finish a reminder or an edit | Done |
| Leave a sheet / go up one | Close / Back |
| Give up typing or talking | Cancel |
| Stop a timer or an answer / quiet one that rang | Stop / OK |
| Do a failed thing again | Try again |
| How much there is | Have, Low, Out |

- It went wrong: "Couldn't save that. Try again." What didn't happen, then what to do. No connection: "You're offline."
  Don't know: "That may not have gone through." Never "Something went wrong", and never blame a server, a model or an API.
- Times: "6 PM", "6:17 PM", "tomorrow at 11 AM", "22 min ago", "3 hr ago". Without AM or PM only on a timeline or next to
  how long ago it was. Dates: "Saturday, December 26", or "Dec 26" in a row.
- Digits for numbers.

## Not here

Things that turn up when nobody chose them. Each one has been taken out of this app or kept out.

**Look**
- Rounded cards in a grid, cards inside cards, pills, chips and badges.
- Gradients, glows, glass, soft shadows, a colored stripe down one side of a box.
- A small gray label over every heading, an icon over every heading, 01 / 02 / 03 on things that aren't steps.
- A row of big numbers with little labels. A chart where a sentence would do.
- Sparkles, chat bubbles, avatars, emoji, a typing effect, a pulsing dot.
- Everything centered. Everything the same size. Everything the same distance apart.
- The font, the purple or the warm orange an app gets by default.

Square corners, ink rules and heavy narrow type can also be picked without thinking. Here they come from store signs, and
they're only right while they do that job: big because it matters, a rule because a part ends.

**Words**
- "Simply", "seamless", "effortless", "at a glance", "all in one place", "get started", "please", "sorry", "oops", "successfully".
- Greetings, cheering, jokes, reassurance ("don't worry", "all set up and ready to go").
- "Not just this, but that." Three of everything. A question as a heading.
- Dashes, semicolons, dots between facts, arrows after links, exclamation marks.
- "Item", "entry", "device", "sync", "request" where the thing has a name.

## Before you call it done

1. Cover the screen, look for one second. Did you see the thing that matters?
2. Is each part drawn the way it is somewhere else? Is there one filled button?
3. Read every word aloud. Cut one.
4. Large text, dark, the wall, a long name, nothing at all, offline.
5. Can you tell what you can press without trying it?
6. `npm test`. If a check stops you, use what's there. If what's there is really wrong, change this file and the check together.
