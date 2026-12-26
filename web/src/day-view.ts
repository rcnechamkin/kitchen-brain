// The weather and the calendar up close, in the sheet. Home's own lines about them are in board.ts.
import { show } from "./actions";
import { calendars, day, events, isOld, unread, weatherNow } from "./day";
import { type Happening, byDay, dayWords, daysAhead, hoursAhead, skyWords, timeWords } from "./daywords";
import { button, el } from "./dom";
import { openAddCalendar, openGemmy } from "./me";
import { dueWords } from "./reminders";
import { close as closeSheet, open as openSheet } from "./sheet";
import { bare, named } from "./signs";

const capital = (s: string): string => s.charAt(0).toUpperCase() + s.slice(1);

/** For the top of Home: "46°, rain till 2 PM". */
export function skyButton(): HTMLElement[] {
  const w = weatherNow();
  const words = w && skyWords(w);
  return words ? [button("skyline", openWeather, `${hoursAhead(w)[0]!.temp}°, ${words}`)] : [];
}

function openWeather(): void {
  const w = weatherNow();
  const hours = w ? hoursAhead(w).slice(0, 12) : [];
  if (!w || !hours.length) return;
  const rain = hours.some((h) => h.chance >= 15);
  const weekday = (date: string, i: number): string => (i || date !== new Date().toLocaleDateString("en-CA") ? new Date(date + "T00:00:00").toLocaleDateString("en", { weekday: "long" }) : "Today");
  openSheet(
    `${hours[0]!.temp}°, ${skyWords(w)}`,
    el("p", { className: "where" }, rain ? "Chance of rain or snow" : "The next 12 hours", w.sunset ? `. Sunset ${w.sunset}.` : ""),
    el("ol", { className: "hours" }, ...hours.map((h) => {
      const at = Date.parse(h.at);
      const level = el("i", {});
      level.style.transform = `scaleY(${h.chance / 100})`;
      return el("li", { ariaLabel: `${new Date(at).toLocaleTimeString("en", { hour: "numeric" })}, ${h.temp} degrees, ${h.chance}% chance` },
        el("b", { className: "num" }, `${h.temp}°`), ...(rain ? [el("span", { className: "well" }, level)] : []), el("span", {}, bare(at).replace(":00", "")));
    })),
    el("ul", { className: "whens days" }, ...daysAhead(w).map((d, i) => el("li", {}, el("div", { className: "g" }, el("b", { className: "sign" }, weekday(d.date, i)), el("span", {}, capital(dayWords(d)))),
      el("p", { className: "num" }, d.high === null ? "" : `${d.high}°`, d.low === null ? "" : el("small", {}, ` ${d.low}°`))))),
    el("p", { className: "where" }, "From the National Weather Service."),
  );
}

/** "Last checked: Yesterday, 3 PM". */
const checked = (): string => `Last checked: ${dueWords(new Date(day.eventsAt).toISOString())}`;

export function openCalendar(): void {
  const add = (): void => {
    closeSheet();
    show("kern");
    openAddCalendar();
  };
  if (!calendars().length) return void openSheet("Calendar", el("p", { className: "review" }, "Add yours to see your day on Home."), button("wide accent", add, "Add a calendar"));
  const names = new Map(calendars().map((c) => [c.id, c.name]));
  const many = names.size > 1;
  const days = byDay(events());
  const missed = unread();
  const about = (e: Happening): string[] => [e.location ?? "", many ? (names.get(e.from) ?? "") : ""].filter(Boolean);
  openSheet(
    "Calendar",
    ...(missed.length ? [el("p", { className: "review" }, `Couldn't check ${named(missed)}. Something may be missing.`)] : []),
    ...(isOld() && day.eventsAt ? [el("p", { className: "review" }, checked())] : []),
    ...days.flatMap(({ day: name, items }) => [
      el("h4", {}, name),
      el("ul", { className: "agenda" }, ...items.map((e) => el("li", {}, el("span", { className: "at" }, timeWords(e)),
        el("div", { className: "g" }, el("b", { className: "sign" }, e.title), ...(about(e).length ? [el("span", {}, about(e).join(", "))] : []))))),
    ]),
    ...(days.length || missed.length || isOld() ? [] : [el("p", { className: "review" }, "Nothing in the next week.")]),
    button("link", () => (closeSheet(), show("kern"), openGemmy()), "Change calendars"),
  );
}
