// Settings > Gemmy: what this person lets it use, how it answers, and what it knows about them. Each person's own, from
// their own phone: kern-core takes the person from this phone's device token, so the other phone shows only the other's.
// A part the server doesn't have (404) isn't shown.
import { clearChats, kern, unpair } from "./kern";
import { button, el } from "./dom";
import { httpsAddress, ifThere, MAX_FILE, meApi, trouble, type Connector, type Doc, type Remembered } from "./me-api";
import { notify } from "./notice";
import { pairingForm } from "./pair-form";
import { field, open, showing } from "./sheet";

const api = (): ReturnType<typeof meApi> => meApi(kern);
const oops = (e: unknown): void => notify(trouble(e));
const count = (words = ""): HTMLElement => el("p", { className: "count" }, words);
const small = (words: string): HTMLElement => el("p", { className: "small" }, words);
const input = (props: Partial<HTMLInputElement>): HTMLInputElement => el("input", { type: "text", autocomplete: "off", autocapitalize: "none", spellcheck: false, ...props });

/** On or off, sent as it's flipped, and put back if it didn't take. */
function toggle(label: string, on: boolean, set: (want: boolean) => Promise<unknown>, said?: (now: boolean) => string): HTMLLabelElement {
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

/** A row that opens another sheet, with a word at the end. */
const row = (label: string, end: string, go: () => void): HTMLLIElement =>
  el("li", {}, button("choice", go, label, end ? `${label}, ${end}` : label), el("span", { className: "n" }, end));

export function openGemmy(back: () => void): void {
  const again = (): void => openGemmy(back);
  const head = count(!kern.token ? "Not paired" : kern.off ? "Paired · switched off" : "Paired");
  const foot = button("link back", back, "All settings");
  if (!kern.token) return void open("Gemmy", pairingForm(), foot);

  const uses = el("ul", { className: "choices" });
  const answers = el("div");
  const knows = el("div");
  const wait = count("Looking…");
  const mine = open(
    "Gemmy",
    head,
    small("Only you see and change these."),
    wait,
    uses,
    answers,
    knows,
    el("h4", { className: "part" }, "This phone"),
    button("wide danger", () => (unpair(), again()), "Unpair this phone"),
    foot,
  );

  // Each part lands on its own: one the server lacks, or can't answer right now, doesn't hold up the rest.
  const parts = { connections: el("li", { hidden: true }), avrana: el("li", { hidden: true }), documents: el("li", { hidden: true }) };
  uses.append(...Object.values(parts));
  const put = (slot: HTMLElement, made: HTMLElement): void => {
    if (!uses.previousElementSibling?.matches("h4")) uses.before(el("h4", { className: "part" }, "What it can use"));
    slot.replaceWith(made);
  };
  let failed = false;
  const part = <T>(asked: Promise<T>, show: (got: T) => void): Promise<void> =>
    ifThere(asked).then((got) => void (got !== null && showing(mine) && show(got)), () => void (failed = true));

  void Promise.all([
    part(api().connectors(), (all) => put(parts.connections, row("Connections", `${all.filter((c) => c.state === "on").length} on`, () => openConnections(again)))),
    part(api().mediaLink(), (l) => (l.linked || l.configured !== false) && put(parts.avrana, row("Avrana", l.linked ? "Linked" : "Not linked", () => openAvrana(again)))),
    part(api().documents(), (d) => put(parts.documents, row("Documents", d.length ? String(d.length) : "None", () => openDocuments(again)))),
    part(api().get(), (me) => {
      answers.append(
        el("h4", { className: "part" }, "How it answers"),
        toggle("Cloud for my questions", me.cloudOptIn, (v) => api().setCloud(v), (on) => (on ? "Gemmy can use the cloud for your questions" : "Gemmy keeps your questions at home")),
        ...(typeof me.personalProvider === "boolean"
          ? [toggle("Use my own assistant account", me.personalProvider, (v) => api().setPersonal(v), (on) => (on ? "Your own account answers you now" : "Your own account is off")), small("Your subscription answers you when it can, instead of the household's paid API.")]
          : []),
      );
    }),
    part(Promise.all([api().get(), api().remembered()]), ([me, kept]) => {
      const chats = kept.conversationTurns;
      const forget = button("wide danger", () => {
        void api().forgetConversations().then((n) => {
          clearChats();
          forget.disabled = true;
          notify(n === 1 ? "Forgot one message" : `Forgot ${n} messages`);
        }, oops);
      }, "Forget our conversations");
      forget.disabled = chats === 0 && !kern.chats.length;
      knows.append(
        el("h4", { className: "part" }, "What it knows about you"),
        el("ul", { className: "choices" }, row("Things it remembers", String(kept.memoryItems), () => openRemembered(me.member, again))),
        forget,
        count(chats === 1 ? "One message kept" : `${chats} messages kept`),
      );
    }),
  ]).then(() => {
    if (failed) wait.textContent = "Couldn't reach all of Gemmy. Try again in a bit.";
    else wait.remove();
  });
}

// ---- what it remembers -----------------------------------------------------------------

function openRemembered(member: string, back: () => void): void {
  const list = el("ul", { className: "choices" });
  const lead = count("Looking…");
  const draw = (items: Remembered[]): void => {
    lead.textContent = items.length ? "" : "Nothing yet";
    list.replaceChildren(
      ...items.map((i) =>
        el(
          "li",
          {},
          el("span", { className: "body" }, el("span", { className: "text" }, el("span", {}, i.content), el("small", {}, i.scope === "household" ? "The household" : "Just you"))),
          button("link", () => {
            void api().forget(i.id).then(() => (draw(items.filter((x) => x.id !== i.id)), notify("Forgot that")), oops);
          }, "Forget", "Forget: " + i.content),
        ),
      ),
    );
  };
  void api().memory(member).then(draw, (e) => (lead.textContent = trouble(e)));
  open("Things it remembers", lead, list, button("link back", back, "Gemmy"));
}

// ---- connections -------------------------------------------------------------------------

const STATE: Record<Connector["state"], string> = { on: "On", off: "Off", needs_setup: "Needs setup", error: "Not working" };

function openConnections(back: () => void): void {
  const again = (): void => openConnections(back);
  const list = el("ul", { className: "choices" });
  const lead = count("Looking…");
  const mine = open(
    "Connections",
    lead,
    list,
    button("wide", () => openAddCalendar(again), "Add a calendar"),
    button("wide", () => openAddServer(again), "Add a server"),
    button("link back", back, "Gemmy"),
  );
  void api().connectors().then(
    (all) => {
      if (!showing(mine)) return;
      if (all.length) lead.remove();
      else lead.textContent = "Nothing connected yet";
      list.replaceChildren(...all.map((c) => row(c.name, STATE[c.state] ?? "", () => openConnection(c, again))));
    },
    (e) => (lead.textContent = trouble(e)),
  );
}

function openConnection(c: Connector, back: () => void): void {
  const remove = button("wide danger", () => {
    remove.disabled = true;
    void api().removeConnector(c.id).then(() => (back(), notify(`${c.name} removed`)), (e) => ((remove.disabled = false), oops(e)));
  }, "Remove");
  const tools = c.tools ?? [];
  const broken = c.state === "error" || c.state === "needs_setup";
  open(
    c.name,
    ...(c.description ? [el("p", { className: "review" }, c.description)] : []),
    ...(broken ? [el("p", { className: "count problem" }, c.detail || STATE[c.state])] : c.detail ? [small(c.detail)] : []),
    ...(c.state === "needs_setup" ? [] : [toggle("Gemmy can use this", c.state !== "off", (v) => api().setConnector(c.id, v).then(() => void (c.state = v ? "on" : "off")))]),
    ...(tools.length
      ? [
          el("h4", { className: "part" }, "What it can do"),
          el("ul", { className: "choices" }, ...tools.map((t) => el("li", {}, el("span", { className: "text" }, el("span", {}, t.description || t.name), el("small", {}, t.access === "write" ? "Can change things" : "Only looks"))))),
        ]
      : []),
    ...(c.removable ? [remove] : []),
    button("link back", back, "Connections"),
  );
}

/** A form that sends once, says what went wrong under itself, and goes back when it worked. */
function addForm(title: string, back: () => void, backTo: string, go: string, parts: Node[], act: () => Promise<string> | string): void {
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
      .then((done) => (back(), notify(done)), (e) => (said.textContent = trouble(e)))
      .finally(() => {
        add.disabled = false;
        add.textContent = go;
      });
  };
  open(title, form, button("link back", back, backTo));
}

const boxed = (label: string, control: HTMLElement): HTMLElement => el("label", { className: "boxed" }, el("span", {}, label), control);

function openAddCalendar(back: () => void): void {
  const name = input({ placeholder: "Family", maxLength: 60, autocapitalize: "words" });
  const url = input({ inputMode: "url", placeholder: "https://…/basic.ics", maxLength: 2000 });
  addForm(
    "Add a calendar",
    back,
    "Connections",
    "Add it",
    [
      boxed("Name", name),
      boxed("Private address", url),
      el("p", { className: "small" }, el("b", {}, "Google: "), "on a computer, Calendar settings, pick the calendar, Integrate calendar, then copy “Secret address in iCal format”."),
      el("p", { className: "small" }, el("b", {}, "iCloud: "), "in the Calendar app, tap Calendars, the ⓘ next to it, turn on Public Calendar, then Share Link."),
      small("Anyone with that address can read the calendar, so keep it to yourself. Gemmy only reads it."),
    ],
    () => {
      const at = httpsAddress(url.value);
      if (!name.value.trim()) return "Give it a name.";
      if (!at) return "That doesn't look like a calendar address.";
      return api().addConnector({ kind: "calendar", name: name.value.trim(), url: at }).then((c) => `${c.name || name.value.trim()} added`);
    },
  );
}

function openAddServer(back: () => void): void {
  const name = input({ placeholder: "Trains", maxLength: 60, autocapitalize: "words" });
  const url = input({ inputMode: "url", placeholder: "https://…/mcp", maxLength: 2000 });
  const token = input({ type: "password", placeholder: "Only if it needs one", maxLength: 2000 });
  addForm(
    "Add a server",
    back,
    "Connections",
    "Add it",
    [boxed("Name", name), boxed("MCP address", url), boxed("Token", token), small("Gemmy sends it what it needs to answer you. Only add ones you trust.")],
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

function openAvrana(back: () => void): void {
  const again = (): void => openAvrana(back);
  const body = el("div", {}, count("Looking…"));
  open("Avrana", body, button("link back", back, "Gemmy"));
  void api().mediaLink().then(
    (l) => {
      if (l.linked) {
        const off = button("wide danger", () => {
          off.disabled = true;
          void api().unlinkMedia().then(() => (again(), notify("Avrana unlinked")), (e) => ((off.disabled = false), oops(e)));
        }, "Unlink");
        body.replaceChildren(
          el("p", { className: "review" }, "Linked. Ask for a movie, a show or a book."),
          ...(typeof l.voice === "boolean"
            ? [toggle("Let the speaker use my Avrana", l.voice, (v) => api().setMediaVoice(v)), small("Anyone in the room can look things up and ask for them as you. It never says what you've been watching.")]
            : []),
          off,
        );
        return;
      }
      const token = input({ type: "password", placeholder: "Gemmy link", ariaLabel: "Gemmy link", maxLength: 400 });
      const said = el("p", { className: "small problem", role: "status" });
      const go = el("button", { type: "submit", className: "wide accent" }, "Link");
      const form = el("form", {}, el("p", { className: "review" }, "Gemmy can find movies, shows and books, and ask for the ones that aren't there."), el("div", { className: "newaisle" }, token), small("Make a Gemmy link in Avrana and paste it here."), go, said);
      form.onsubmit = (event) => {
        event.preventDefault();
        const link = token.value.replace(/\s+/g, "");
        if (!link) return void (said.textContent = "Paste the link first.");
        go.disabled = true;
        said.textContent = "";
        void api().linkMedia(link).then(() => (again(), notify("Avrana linked")), (e) => ((go.disabled = false), (said.textContent = trouble(e))));
      };
      body.replaceChildren(form);
    },
    (e) => body.replaceChildren(count(trouble(e))),
  );
}

// ---- documents ----------------------------------------------------------------------------------

function openDocuments(back: () => void): void {
  const again = (): void => openDocuments(back);
  const list = el("ul", { className: "choices" });
  const lead = count("Looking…");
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
  const mine = open("Documents", lead, list, field("Share with the household", share), add, file, said, small("Text, PDF, Word, a photo of a page, or a recording."), button("link back", back, "Gemmy"));
  void api().documents().then(
    (docs) => {
      if (!showing(mine)) return;
      const draw = (left: Doc[]): void => {
        lead.hidden = !!left.length;
        lead.textContent = "None yet";
        list.replaceChildren(...left.map((d) => docRow(d, () => draw(left.filter((x) => x !== d)))));
      };
      draw(docs);
    },
    (e) => (lead.textContent = trouble(e)),
  );
}

function docRow(d: Doc, gone: () => void): HTMLLIElement {
  const title = d.title.replace(/^upload:/, ""); // what a file sent without a title is called
  return el(
    "li",
    {},
    el("span", { className: "body" }, el("span", { className: "text" }, el("span", {}, title), el("small", {}, d.scope === "household" ? "The household" : "Just you"))),
    button("link", () => void api().removeDocument(d.id).then(() => (gone(), notify(`${title} deleted`)), oops), "Delete", "Delete " + title),
  );
}
