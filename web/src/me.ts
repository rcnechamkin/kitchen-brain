// "Kern, just for me": each person's own Kern privacy, from their own phone (sprint 2, WS5).
// Cloud use for their own questions, what Kern remembers about them (and forgetting it), and their
// conversations. kern-core takes the person from this phone's device token, so the other person's
// phone shows and changes only the other person's.
import { button, el } from "./dom";
import { clearConversation, kern } from "./kern";
import { meApi, type Remembered } from "./me-api";
import { notify } from "./notice";
import { field, open } from "./sheet";

const api = (): ReturnType<typeof meApi> => meApi(kern);
const trouble = (): void => notify("Couldn't reach Kern. Try again.");

export function openKernMe(back: () => void): void {
  const cloud = el("input", { type: "checkbox", role: "switch", disabled: true });
  const counts = el("p", { className: "count" }, "Looking…");
  const see = el("li", {});
  let turns = 0;
  const forgetChats = button("wide danger", () => {
    void api().forgetConversations().then((n) => { clearConversation(); turns = 0; forgetChats.disabled = true; notify(n === 1 ? "Forgot one message" : `Forgot ${n} messages`); }, trouble);
  }, "Forget our conversations");
  forgetChats.disabled = true;

  cloud.onchange = () => {
    const want = cloud.checked;
    cloud.disabled = true;
    void api().setCloud(want).then(
      (now) => { cloud.checked = now.cloudOptIn; cloud.disabled = false; notify(now.cloudOptIn ? "Kern can use the cloud for your questions" : "Kern keeps your questions at home"); },
      () => { cloud.checked = !want; cloud.disabled = false; trouble(); },
    );
  };

  void Promise.all([api().get(), api().remembered()]).then(
    ([now, kept]) => {
      cloud.checked = now.cloudOptIn;
      cloud.disabled = false;
      turns = kept.conversationTurns;
      forgetChats.disabled = turns === 0;
      counts.textContent = `${kept.memoryItems === 1 ? "One thing" : kept.memoryItems + " things"} remembered · ${turns === 1 ? "one message" : turns + " messages"} kept`;
      see.replaceChildren(button("choice", () => openRemembered(now.member, () => openKernMe(back)), "What Kern remembers", "What Kern remembers"), el("span", { className: "n" }, String(kept.memoryItems)));
    },
    () => { counts.textContent = "Couldn't reach Kern."; },
  );

  open(
    "Kern, just for me",
    el("p", { className: "count" }, "Only you see and change these. Your partner has their own."),
    field("Cloud for my questions", cloud),
    counts,
    el("ul", { className: "choices" }, see),
    forgetChats,
    button("link back", back, "Settings"),
  );
}

function openRemembered(member: string, back: () => void): void {
  const list = el("ul", { className: "choices" });
  const lead = el("p", { className: "count" }, "Looking…");
  const draw = (items: Remembered[]): void => {
    lead.textContent = items.length ? "" : "Nothing yet.";
    list.replaceChildren(
      ...items.map((i) =>
        el(
          "li",
          {},
          el("span", { className: "body" }, i.content, el("br"), el("small", {}, i.scope === "household" ? "The household" : "Just you")),
          button("link", () => {
            void api().forget(i.id).then(() => { draw(items.filter((x) => x.id !== i.id)); notify("Forgot that"); }, () => notify("Couldn't forget that. Try again."));
          }, "Forget"),
        ),
      ),
    );
  };
  void api().memory(member).then(draw, () => { lead.textContent = "Couldn't reach Kern."; });
  open("What Kern remembers", lead, list, button("link back", back, "Kern, just for me"));
}
