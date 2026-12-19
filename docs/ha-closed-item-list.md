# HA voice: close the `shop_item` slot (proposal, NOT applied, owner decision)

> **STATUS: NOT RECOMMENDED as built (independent review + a second measurement, Sprint 3 WS2).** Do not merge or apply
> this branch. Closing `shop_item` stops kitchen templates taking small talk, but it also stops them matching any
> item that is not exactly in the list, and those phrases then match Home Assistant's own built-in shopping list
> (`HassShoppingListAddItem`): a silent write to the WRONG list. MEASURED offline with hassil on the branch's
> sentences vs `rc/2026-12-19` (14 "add ... to the list" phrases, G9 throwaway container, no HA touched):
> "add kumquats to the list", "add eggs and milk to the list", "add 2% milk to the list", "add two dozen eggs to the
> list", "add sriracha to the shopping list", "add almond milk to the list", "add the good butter to the list" and
> "add bread and butter to the shopping list" all go to the built-in shopping list on the branch (KitchenAddItem on
> rc); only exact catalog names (Milk, Eggs, Oat Milk, Paper Towels) still reach Kitchen Brain. Also: the list file is
> static (the sync script prints a reminder, it does not reload HA), its `awk` range copies from `shop_item:` to
> end of file (correct only while `shop_item` is the last list), and the speech recognizer already limits what is
> heard to catalog words. Prerequisite if ever revisited: remove HA's built-in `shopping_list` intents (option 2
> below) AND have the sync call `conversation.reload` AND parse the YAML properly. The router work in Kern
> (ADR-0027) handles the small-talk case on the Kern side instead and does not depend on this branch.

Sprint 3 WS2. Branch `sprint/s3-ws2-ha-grammar`. Nothing here touches the live Home Assistant.

## The problem

`ha/custom_sentences/en/kitchen.yaml` declares `shop_item` as a **wildcard**. Home Assistant tries these sentences
first, and a match goes straight to Kitchen Brain with **no fall-through to Kern**. So ordinary talk that merely
contains a kitchen template is taken by the kitchen: "we got a new puppy" is KitchenHaveItem, "do we have any plans
tonight" is KitchenCheckItem, "we're out of time" is KitchenAddItem (made safe, not correct, by `strict: yes`).

## What-if (MEASURED offline with hassil, 240 synthetic utterances, G9 throwaway container, no HA touched)

Closed list = the 27 synthetic catalog names in `kitchen_items.yaml` (on the owner's HA it would be the real catalog).

| | Wildcard (live) | Closed list |
|---|---|---|
| Voice utterances wrongly taken by a Kitchen intent | 8 | 1 (the remaining one is a built-in timer match, not kitchen) |
| "we got a new puppy", "we have guests tonight", "I need a vacation", "I'm low on energy", "do we have any plans tonight", "got any ideas for dinner" | kitchen | Kern |
| "do we have Dune" / "do we have The Bear" (chat, media) | KitchenCheckItem | Kern (then the router decides) |
| Real commands naming a catalog item ("add oat milk to the costco list", "we're out of eggs", "take eggs off the list", ...) | kitchen | kitchen (unchanged, pinned by `ha/test_sentences.py`) |
| Match cost | p50 0.96 ms, p95 1.74 ms | same to within noise (p50 0.99 ms, p95 1.71 ms), 26 MB resident either way |

## The side effect you must decide about

With a wildcard "eggs and milk" is **one** slot and Kitchen Brain splits it. With a closed list "eggs and milk" is not
an item, so:

- **"add eggs and milk to the list" (and "Add eggs and bread to the shopping list") now matches Home Assistant's
  built-in `HassShoppingListAddItem`.** That puts one item named "eggs and milk" on **HA's own shopping list**, not
  Kitchen Brain's. This is a silent wrong-place write. MEASURED (`ClosedItemList.test_known_side_effect_...`).
- "add eggs and milk to the costco list" and "I ran out of eggs and milk" match nothing and go to Kern (slower, about
  1 to 5 s and a cloud call, but correct: Kern's router splits and adds them through Kitchen Brain).
- Clauses ("add what I still need for the chili to the shopping list", "put everything for tacos on the list") also
  fall to the built-in intent the same way.
- An item that is new (not in the catalog yet) no longer creates itself by voice: "we need kumquats" goes to Kern.
  Today `strict` already makes the short templates refuse unknown items; the explicit "add X to the list" forms do
  create one.

## Options

1. **Keep the wildcard** (do nothing). Hijacks stay; KB never sees fewer wrong matches. Kern's router already refuses
   to be hijacked on the chat side.
2. **Close the list** (this branch) and **turn off HA's built-in shopping-list intents** for the household (remove the
   `shopping_list` integration, or exclude those intents in the conversation agent), so a multi-item add falls to Kern
   instead of HA's list. Cleanest result of the tested options. Needs a one-time change on the HA host (not tested here).
3. **Close the list and accept** the side effect for two-item phrases. Not recommended: silent writes to the wrong list.
4. **Close the list for the short, list-less templates only** (`out of`, `we need`, `we have`, `low on`, `do we have`)
   and keep the wildcard on the explicit "add X to the Y list" forms. Fixes the 7 voice hijacks (they are all
   list-less templates) and does not change any "add ... to the list" phrase, so no built-in collision and no
   multi-item regression. Not built or tested here: it needs a second list under another slot name that still reaches `intent_script` as `shop_item` (hassil's `{list:slot}` form), which I have not verified. Worth trying first if you want to keep voice "add X and Y" working.

## What is in the branch

- `ha/custom_sentences/en/kitchen.yaml`: `shop_item` wildcard removed (comment says where the list comes from).
- `ha/custom_sentences/en/kitchen_items.yaml`: synthetic example list (replaced on the HA host by the generated one).
- `ha/kitchen-items-sync.sh`: derives the same list from Kitchen Brain's existing `GET /api/v1/voice/sentences.yaml`
  (read-only GET with the existing key handling); writes it next to the sentences; reload with `conversation.reload`.
  Needs no server change. Not scheduled, not installed.
- `ha/test_sentences.py`: `ClosedItemList` (hijacks gone, known items still match, the side effect pinned) and the two
  multi-item rows moved out of `WildcardDefect.REAL`.

## Not verified

- Home Assistant's own loader merging a second `custom_sentences/en/*.yaml` that only carries `lists:`: VERIFIED with
  hassil's `merge_dict` (what the tests use), ASSUMED for HA itself. Check on a staging HA first.
- The real catalog: the what-if used 27 synthetic names. A catalog that spells things the way people say them matters;
  the generator reuses KB's own spoken forms and plurals.
