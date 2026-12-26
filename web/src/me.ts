// Gemmy's Settings: what it can reach, what it remembers, how it answers, this phone. Each person's own, from their own
// phone: kern-core takes the person from this phone's device token, so the other phone shows only the other's.
// A part the server doesn't have (404) isn't shown.
import { refreshDay } from "./day";
import { alertsStop } from "./alerts";
import { setMe, show } from "./actions";
import { clearChats, kern, signIn, turnedDown, unpair } from "./kern";
import { button, chevron, el, icon } from "./dom";
import { httpsAddress, ifThere, MAX_FILE, meApi, Refused, trouble, type Connector, type Doc, type Remembered } from "./me-api";
import { openMenu } from "./menu";
import { notify } from "./notice";
import { pairingForm } from "./pair-form";
import { closePanel, openPanel, panel, showingPanel, type Panel } from "./panel";
import { alertSwitch, boxed, field, openSettings } from "./sheet";
import { state } from "./state";
import type { View } from "./types";

const api = (): ReturnType<typeof meApi> => meApi(kern);
const oops = (e: unknown): void => notify(trouble(e));
const small = (words: string): HTMLElement => el("p", { className: "small" }, words);
const soft = (words = ""): HTMLElement => el("p", { className: "small pad", role: "status" }, words);
const input = (props: Partial<HTMLInputElement>): HTMLInputElement => el("input", { type: "text", autocomplete: "off", autocapitalize: "none", spellcheck: false, ...props });

/** A heading like an aisle's on the list: the name, then a dashed rule. */
const heading = (words: string): HTMLElement => el("h2", { className: "part" }, el("span", {}, words), el("i", { className: "rule" }));
const rows = (...items: Node[]): HTMLUListElement => el("ul", { className: "rows" }, ...items);

/** On or off, sent as it's flipped, and put back if it didn't take. */
function toggle(label: string, on: boolean, set: (want: boolean) => Promise<unknown>, said?: (now: boolean) => string): HTMLElement {
  const box = el("input", { type: "checkbox", role: "switch", checked: on });
  box.onchange = () => {
    const want = box.checked;
    box.disabled = true;
    void set(want)
      .then(() => said && notify(said(want)), (e) => ((box.checked = !want), oops(e)))
      .finally(() => (box.disabled = false));
  };
  return field(label, box);
}

/** A row that opens something, with a word at the end. */
function row(label: string, end: string, go: () => void, cls = "", sub = "", dots = false): HTMLLIElement {
  const text = el("span", { className: "rl" }, label, ...(sub ? [el("small", {}, sub)] : []));
  const b = button("choice " + cls, go, text, [label, sub, end].filter(Boolean).join(" "));
  if (end) b.append(el("span", { className: "state" }, end));
  if (!dots && !cls.includes("more")) b.append(chevron());
  if (dots) {
    const more = icon("more");
    more.classList.add("dots3");
    b.append(more);
    b.ariaHasPopup = "menu";
  }
  return el("li", { className: sub ? "row two" : "row" }, b);
}

/** A screen under Settings, with Back at the top left. */
const under = (title: string, ...body: Node[]): Panel => openPanel({ title, back: "Back", goBack: openGemmy, body: el("div", { className: "panel" }, ...body) });

/** Asked before something that can't be taken back. */
const sure = (title: string, words: string, does: string, act: (b: HTMLButtonElement) => void): Panel => {
  const b = button("wide danger", () => act(b), does);
  return under(title, el("p", { className: "review" }, words), b);
};

/** Where Settings was opened from, to go back there. */
let from: View | null = null;
const leave = (): void => {
  const to = from;
  from = null;
  closePanel();
  if (to) show(to);
};

/** Rows shown before "N more". */
const SHOWN = 4;

const openUnpair = (): Panel =>
  under(
    "Unpair this phone",
    el("p", { className: "review" }, "Your chats on this phone are deleted. What Gemmy remembers stays."),
    button("wide danger", () => {
      void (void alertsStop(false), unpair()).then((cancelled) => notify(cancelled ? "This phone is unpaired" : "Unpaired here, but Gemmy couldn't cancel this phone's access"));
      openGemmy();
    }, "Unpair and delete chats"),
  );

export function openGemmy(): void {
  if (state.view !== "kern") {
    from = state.view;
    show("kern");
  } else if (!panel()) from = null;
  const body = el("div", { className: "panel" });
  const mine = openPanel({ title: "Gemmy settings", back: "Close", goBack: leave, body });
  if (!kern.token) return void body.append(pairingForm());
  if (kern.refused) return void body.append(pairingForm(), heading("This phone"), rows(row("All settings", "", openSettings), row("Unpair this phone", "", openUnpair, "danger")));

  const connections = el("div", { hidden: true });
  const knows = el("div", { hidden: true });
  const answers = el("div", { hidden: true });
  const wait = soft("Looking…");
  body.append(
    ...(kern.off ? [soft("Gemmy is switched off.")] : []),
    wait,
    knows,
    connections,
    answers,
    heading("This phone"),
    ...alertSwitch("Timer and reminder alerts"),
    rows(
      row("Name", state.me || "Not set", openName),
      row("All settings", "", openSettings),
      row("Unpair this phone", "", openUnpair, "danger"),
    ),
  );

  // Each part lands on its own: one the server lacks, or can't answer right now, doesn't hold up the rest.
  const links = rows();
  const slot = { connectors: el("li", { hidden: true }), avrana: el("li", { hidden: true }), calendar: el("li", { hidden: true }), server: el("li", { hidden: true }) };
  links.append(...Object.values(slot));
  connections.append(heading("Connections"), links);
  const about = rows();
  const old = el("div", {});
  const facts = rows();
  const docs = rows();
  const talk = rows();
  knows.append(heading("What Gemmy remembers"), about, old, facts, docs, talk);

  let failed = false;
  const token = kern.token;
  const part = <T>(asked: Promise<T>, show: (got: T) => void): Promise<void> =>
    ifThere(asked).then((got) => void (got !== null && showingPanel(mine) && show(got)), (e) => {
      failed = true;
      if (!(e instanceof Refused) || e.status !== 401 || kern.refused) return;
      turnedDown(token);
      if (showingPanel(mine)) openGemmy();
    });

  void Promise.all([
    part(api().connectors(), (all) => {
      connections.hidden = false;
      slot.connectors.replaceWith(...all.map((c) => row(c.name, stateOf(c), () => openConnection(c))));
      slot.calendar.replaceWith(row("Add a calendar", "", openAddCalendar, "accentrow"));
      slot.server.replaceWith(row("Add a server", "", openAddServer, "accentrow"));
    }),
    part(api().mediaLink(), (l) => {
      if (!l.linked && l.configured === false) return;
      connections.hidden = false;
      slot.avrana.replaceWith(row("Avrana", l.linked ? "Connected" : "Not connected", openAvrana));
    }),
    part(api().about(), (a) => {
      knows.hidden = false;
      const first = a.text.split("\n")[0]!;
      about.append(row("About you", a.text ? "" : "Nothing yet", () => openAbout(a.text, a.max, a.withheld), "", first.length > 60 ? first.slice(0, 57).trimEnd() + "…" : first));
    }),
    part(api().old(), (items) => items.length && old.replaceChildren(...stillTrue(items))),
    part(api().documents(), (d) => {
      knows.hidden = false;
      docs.append(row("Documents", d.length ? String(d.length) : "None", openDocuments));
    }),
    part(api().get(), (me) => {
      answers.hidden = false;
      answers.append(
        heading("How it answers"),
        toggle("Send my questions to the cloud", me.cloudOptIn, (v) => api().setCloud(v), (on) => (on ? "Gemmy can use the cloud for your questions" : "Gemmy keeps your questions at home")),
        ...(typeof me.personalProvider === "boolean"
          ? [toggle("Use my own assistant account", me.personalProvider, (v) => api().setPersonal(v), (on) => (on ? "Your own account answers you now" : "Your own account is off"))]
          : []),
      );
    }),
    part(Promise.all([api().get(), api().remembered()]), ([me, kept]) => {
      knows.hidden = false;
      const forget = row("Forget our conversations", "", () => {
        sure("Forget our conversations", "Your chats with Gemmy are deleted, here and everywhere else. What Gemmy remembers stays.", "Forget them", (b) => {
          b.disabled = true;
          void api().forgetConversations().then((n) => {
            clearChats();
            openGemmy();
            notify(n === 1 ? "Forgot one message" : `Forgot ${n} messages`);
          }, (e) => ((b.disabled = false), oops(e)));
        });
      }, "danger");
      forget.querySelector("button")!.disabled = kept.conversationTurns === 0 && !kern.chats.length;
      talk.append(forget);
      if (kept.memoryItems) void part(api().memory(me.member), (items) => remembered(facts, items));
    }),
  ]).then(() => {
    if (failed) wait.textContent = "Couldn't load some of this. Try again.";
    else wait.remove();
  });
}

/** What someone wants Gemmy to know every time. Theirs to write and to change. */
function openAbout(text: string, max: number, withheld = false): void {
  const box = el("textarea", { value: text, rows: 9, maxLength: max, placeholder: "Allergic to peanuts.\nKeep answers short.\nSam is my brother, in Boise." });
  const save = el("button", { type: "submit", className: "wide accent" }, "Save");
  const said = el("p", { className: "small problem", role: "status" });
  const form = el("form", {}, boxed("What should Gemmy always know?", box), small("The other phone can't see this. It goes along with your questions."), ...(withheld ? [small("Your own account isn't sent this yet, so answers from there won't use it.")] : []), save, said);
  form.onsubmit = (event) => {
    event.preventDefault();
    save.disabled = true;
    said.textContent = "";
    void api().setAbout(box.value).then(() => (openGemmy(), notify("Saved")), (e) => ((save.disabled = false), (said.textContent = trouble(e))));
  };
  under("About you", form);
}

/** Old ones, a few at a time: true still, or let go. */
function stillTrue(items: { id: string; text: string; since: string }[]): Node[] {
  const list = rows(...items.map((i) => {
    const settle = (go: Promise<unknown>, words: string): void => void go.then(() => (li.remove(), list.childElementCount || list.previousSibling?.remove(), notify(words)), oops);
    const forget = button("wide", () => openMenu(forget, [{ label: "Forget", act: () => settle(api().forget(i.id), "Forgot that"), cls: "danger" }], i.text), "Forget", `Forget: ${i.text}`);
    const li = el("li", { className: "row two still" }, el("span", { className: "rl" }, i.text, el("small", {}, "Since " + since(i.since))),
      button("wide", () => settle(api().stillTrue(i.id), "Kept"), "Yes", `Yes, still true: ${i.text}`), forget);
    return li;
  }));
  return [el("p", { className: "small pad" }, "Still true?"), list];
}

/** "Dec 26", with the year when it isn't this one. */
const since = (at: string): string => {
  const d = new Date(at);
  return d.toLocaleDateString("en", { month: "short", day: "numeric", ...(d.getFullYear() === new Date().getFullYear() ? {} : { year: "numeric" }) });
};

/** What it keeps, in words. Tap one to forget it. */
function remembered(list: HTMLUListElement, items: Remembered[], all = false): void {
  const cut = all || items.length <= SHOWN + 1 ? items : items.slice(0, SHOWN);
  list.replaceChildren(
    ...cut.map((i) => {
      const li = row(i.content, "", () => {
        const forget = (): void => void api().forget(i.id).then(() => (remembered(list, items.filter((x) => x.id !== i.id), all), notify("Forgot that")), oops);
        openMenu(li.querySelector("button")!, [{ label: "Forget", act: forget, cls: "danger" }], "Remembered");
      }, "", (i.scope === "household" ? "The household" : "Only you") + (i.createdAt ? `, since ${since(i.createdAt)}` : ""), true);
      return li;
    }),
    ...(items.length > cut.length ? [row(`${items.length - cut.length} more`, "", () => remembered(list, items, true), "accentrow more")] : []),
  );
}

function openName(): void {
  const name = input({ value: state.me ?? "", maxLength: 30, placeholder: "Your name", autocapitalize: "words", enterKeyHint: "done" });
  const form = el("form", {}, boxed("Name", name), el("button", { type: "submit", className: "wide accent" }, "Save"));
  form.onsubmit = (event) => {
    event.preventDefault();
    setMe(name.value);
    openGemmy();
  };
  under("Name", form);
}

// ---- connections -------------------------------------------------------------------------

const STATE: Record<Connector["state"], string> = { on: "On", off: "Off", needs_setup: "Needs setup", error: "Not working" };
const stateOf = (c: Connector): string => (c.state === "on" && c.name !== "Web search" ? "Connected" : (STATE[c.state] ?? ""));

function openConnection(c: Connector): void {
  const remove = button("wide danger", () => void sure(`Remove ${c.name}`, "Gemmy won't be able to use it. You can add it again.", "Remove", (b) => {
    b.disabled = true;
    void api().removeConnector(c.id).then(() => (void refreshDay(true), openGemmy(), notify(`${c.name} removed`)), (e) => ((b.disabled = false), oops(e)));
  }), "Remove");
  const tools = c.tools ?? [];
  const broken = c.state === "error" || c.state === "needs_setup";
  under(
    c.name,
    ...(c.description ? [el("p", { className: "review" }, c.description)] : []),
    ...(broken ? [el("p", { className: "small problem pad" }, c.detail || STATE[c.state])] : c.detail ? [small(c.detail)] : []),
    ...(c.state === "needs_setup" ? [] : [toggle("Gemmy can use this", c.state !== "off", (v) => api().setConnector(c.id, v).then(() => (void refreshDay(true), void (c.state = v ? "on" : "off")))),
      ...(c.kind === "calendar" ? [toggle(SHARE, !!c.household, (v) => api().shareConnector(c.id, v).then(() => void (c.household = v))), small(SHARED)] : [])]),
    ...(tools.length
      ? [
          heading("What it can do"),
          rows(...tools.map((t) => el("li", { className: "row two" }, el("span", { className: "rl" }, t.description || t.name, el("small", {}, t.access === "write" ? "Can change things" : "Only looks"))))),
        ]
      : []),
    ...(c.removable ? [remove] : []),
  );
}

/** A form that sends once, says what went wrong under itself, and goes back when it worked. */
function addForm(title: string, go: string, parts: Node[], act: () => Promise<string> | string): void {
  const said = el("p", { className: "small problem", role: "status" });
  const add = el("button", { type: "submit", className: "wide accent" }, go);
  const form = el("form", { noValidate: true }, ...parts, add, said);
  form.onsubmit = (event) => {
    event.preventDefault();
    if (add.disabled) return;
    const doing = act();
    if (typeof doing === "string") return void (said.textContent = doing);
    said.textContent = "";
    add.disabled = true;
    add.textContent = "Checking…";
    void doing
      .then((done) => (openGemmy(), notify(done)), (e) => (said.textContent = trouble(e)))
      .finally(() => {
        add.disabled = false;
        add.textContent = go;
      });
  };
  under(title, form);
}


const SHARE = "Share it with the house";
const SHARED = "The speaker and the other phones can read it. Without this, only you can, in the app.";

export function openAddCalendar(): void {
  let household = false;
  const name = input({ placeholder: "Family", maxLength: 60, autocapitalize: "words" });
  const url = input({ inputMode: "url", placeholder: "https://…/basic.ics", maxLength: 2000 });
  addForm(
    "Add a calendar",
    "Add",
    [
      boxed("Name", name),
      boxed("Private address", url),
      el("p", { className: "small" }, el("b", {}, "Google: "), "on a computer, Calendar settings, your calendar, “Secret address in iCal format”."),
      el("p", { className: "small" }, el("b", {}, "iCloud: "), "tap ⓘ by the calendar, Public Calendar, Share Link."),
      small("Anyone with the address can read it. Gemmy only reads."),
      toggle(SHARE, false, async (v) => void (household = v)),
      small(SHARED),
    ],
    () => {
      const at = httpsAddress(url.value);
      if (!name.value.trim()) return "Give it a name.";
      if (!at) return "That doesn't look like a calendar address.";
      return api().addConnector({ kind: "calendar", name: name.value.trim(), url: at, household }).then((c) => (void refreshDay(true), c)).then((c) => `${c.name || name.value.trim()} added`);
    },
  );
}

function openAddServer(): void {
  const name = input({ placeholder: "Trains", maxLength: 60, autocapitalize: "words" });
  const url = input({ inputMode: "url", placeholder: "https://…/mcp", maxLength: 2000 });
  const token = input({ type: "password", placeholder: "Only if it needs one", maxLength: 2000 });
  addForm(
    "Add a server",
    "Add",
    [boxed("Name", name), boxed("Server address", url), boxed("Token or key", token), small("Only add ones you trust.")],
    () => {
      const at = httpsAddress(url.value);
      const key = token.value.trim();
      if (!name.value.trim()) return "Give it a name.";
      if (!at) return "It needs an https address.";
      return api().addConnector({ kind: "mcp", name: name.value.trim(), url: at, ...(key ? { token: key } : {}) }).then((c) => `${c.name || name.value.trim()} added`);
    },
  );
}

// ---- Avrana -----------------------------------------------------------------------------------

function openAvrana(): void {
  const again = openAvrana;
  const body = el("div", {}, soft("Looking…"));
  under("Avrana", body);
  void api().mediaLink().then(
    (l) => {
      if (l.linked) {
        const off = button("wide danger", () => {
          off.disabled = true;
          void api().unlinkMedia().then(() => (again(), notify("Avrana disconnected")), (e) => ((off.disabled = false), oops(e)));
        }, "Disconnect Avrana");
        body.replaceChildren(
          el("p", { className: "review" }, "Connected. Ask for a film, a show or a book, or what's on your lists."),
          ...(typeof l.voice === "boolean"
            ? [toggle("Let the speaker use my Avrana", l.voice, (v) => api().setMediaVoice(v)), small("Anyone in the room can ask as you. It never says what you've been watching.")]
            : []),
          ...(typeof l.claude === "boolean"
            ? [toggle("Let Claude Code use my Avrana", l.claude, (v) => api().setMediaClaude(v)), small("Only a computer you've connected to Gemmy.")]
            : []),
          off,
        );
        return;
      }
      if (kern.signIn) {
        const why = el("p", { className: "small problem", role: "status" });
        const start = button("wide accent", () => {
          start.disabled = true;
          void signIn().then((said) => ((start.disabled = false), (why.textContent = said ?? "")));
        }, "Sign in with Avrana");
        body.replaceChildren(start, why);
        return;
      }
      const token = input({ type: "password", placeholder: "Gemmy link", ariaLabel: "Gemmy link", maxLength: 400 });
      const said = el("p", { className: "small problem", role: "status" });
      const go = el("button", { type: "submit", className: "wide accent" }, "Connect");
      const form = el("form", {}, el("div", { className: "newaisle" }, token), small("Make a Gemmy link in Avrana and paste it here."), go, said);
      form.onsubmit = (event) => {
        event.preventDefault();
        const link = token.value.replace(/\s+/g, "");
        if (!link) return void (said.textContent = "Paste the link first.");
        go.disabled = true;
        said.textContent = "";
        void api().linkMedia(link).then(() => (again(), notify("Avrana connected")), (e) => ((go.disabled = false), (said.textContent = trouble(e))));
      };
      body.replaceChildren(form);
    },
    (e) => body.replaceChildren(soft(trouble(e))),
  );
}

// ---- documents ----------------------------------------------------------------------------------

function openDocuments(): void {
  const again = openDocuments;
  const list = rows();
  const lead = soft("Looking…");
  const file = el("input", { type: "file", accept: ".txt,.md,.pdf,.docx,.wav,image/*,application/pdf,text/plain", className: "sr", tabIndex: -1, ariaLabel: "Choose a file" });
  const share = el("input", { type: "checkbox", role: "switch" });
  const said = el("p", { className: "small problem", role: "status" });
  const add = button("wide", () => file.click(), "Add a document");
  file.onchange = () => {
    const f = file.files?.[0];
    file.value = "";
    if (!f) return;
    said.textContent = f.size > MAX_FILE ? "That's over 25 MB." : "";
    if (f.size > MAX_FILE) return;
    add.disabled = true;
    add.textContent = "Reading it…";
    void api().addDocument(f, share.checked ? "household" : "personal").then(
      () => (again(), notify(`${f.name} added`)),
      (e) => {
        add.disabled = false;
        add.textContent = "Add a document";
        said.textContent = trouble(e);
      },
    );
  };
  const mine = under("Documents", lead, list, field("Share with the household", share), add, file, said, small("Text, PDF, Word, a photo or a recording."));
  void api().documents().then(
    (docs) => {
      if (!showingPanel(mine)) return;
      const draw = (left: Doc[]): void => {
        lead.hidden = !!left.length;
        lead.textContent = "No documents yet.";
        list.replaceChildren(...left.map((d) => docRow(d, () => draw(left.filter((x) => x !== d)))));
      };
      draw(docs);
    },
    (e) => (lead.textContent = trouble(e)),
  );
}

function docRow(d: Doc, gone: () => void): HTMLLIElement {
  const title = d.title.replace(/^upload:/, ""); // what a file sent without a title is called
  const del = button("do", () => openMenu(del, [{ label: "Delete", act: () => void api().removeDocument(d.id).then(() => (gone(), notify(`${title} deleted`)), oops), cls: "danger" }], title), "Delete", "Delete " + title);
  return el(
    "li",
    { className: "row two" },
    el("span", { className: "rl" }, title, el("small", {}, d.scope === "household" ? "The household" : "Only you")),
    del,
  );
}
