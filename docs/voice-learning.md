# Voice learning: who owns what

Status: proposal for the owner (written 2026-12-18, sprint WS2). Nothing here changes what runs;
it says where each piece lives and who may change it, so the next piece of work has one obvious home.

## The loop today

```
puck -> HA -> STT (parakeet-fix, corrector) -> HA matcher (custom sentences) -> Kitchen Brain /voice/*   ~10-30 ms
                                                   | no match
                                                   v
                                               Kern (cloud model)                                       1-5 s
```

Around it: the hourly vocabulary refresh, the weekly phrase report (what went to Kern, which fixed
phrases would have caught it), the owner-run `apply-learned-phrases.sh`, and the weekly TTS cache warm.

## Decisions

| Piece | Owner | Why | Where it lives |
|---|---|---|---|
| Kitchen sentences (add/low/have/check/list/move/undo/dinner) and their replies | **Kitchen Brain** | Domain logic and every word it says. AGENTS.md: a new sentence goes in `src/voice.rs` and `ha/custom_sentences/en/kitchen.yaml` together. | KB repo `ha/`, `src/voice.rs` |
| Item and store names (the catalog) | **Kitchen Brain** | It is the source of truth; everyone else reads it (`/api/v1/items`, `/lists`). | KB |
| Device, area, weather, time, timer sentences | **Home Assistant config** | They map to HA's own intents and entities. Kern and KB must not know entity ids. Today they sit in KB's `ha/custom_sentences/en/` (weather.yaml, household.yaml, learned.yaml) because there is no HA-config repo; keep them there until one exists, then move them together. | KB `ha/` for now |
| Which entities Assist can hear (exposure, aliases, "Corner Lamp") | **Home Assistant (owner)** | Exposure is a household decision and a security boundary. | HA UI |
| Speech-to-text and its household-word corrector (`correct.py`, `corrections.txt`, `food_words.txt`, eval set) | **voice infra** (`ha/parakeet`) | It runs before HA and before Kern; it must work with Kern and the internet down. It only reads names (pull), never writes to KB or Kern. | KB `ha/parakeet` for now |
| Vocabulary build (`vocab_build.py`) | **voice infra**, reading KB and HA | Pull model: KB and HA stay the sources of truth. Sends the KB API key when one is set; fails loudly, keeps the old file. | KB `ha/parakeet` |
| Weekly phrase report and suggestions | **voice infra**; suggestions only | Needs the heard log, HA's matcher and KB's names. Writes a proposal file; changes nothing. | KB `ha/phrase-report.*` |
| Applying a learned phrase | **the owner**, by hand | `apply-learned-phrases.sh` stays owner-run. No agent, cron job or model adds a sentence. | KB `ha/apply-learned-phrases.sh` |
| Which request goes to a model, what it answers, confirmations, memory, identity, who may do what | **Kern** | Everything HA could not match. Kern never decides a kitchen sentence and never edits sentences. | kern-core |
| TTS voice, cache warm | **voice infra** | Reads KB's fixed replies (via its "changes nothing" voice reads), writes only HA's TTS cache. | KB `ha/tts-warm.*` |

## What Kern should and should not do

- Kern **should** keep answering every request HA does not match. That is its job and the safety net.
- Kern **should** expose, read-only, the turns that reached it on the voice channel (text, time, how long it took, whether a tool ran) so the phrase report can use them instead of guessing from the STT log. Not built; a small read endpoint on the existing audit trail would do. Until then the STT heard log is the source and "went to Kern" is inferred from HA's matcher (this is what `phrase-report.py` does and it agrees with the live matcher: 194 of 194 phrases in the 2026-12-18 check).
- Kern **should not** learn phrases, write sentence files, or call `apply-learned-phrases.sh`. A model proposing deterministic rules that then run without review is exactly the "models are sources of truth" failure the principles rule out.
- Kern **should not** hold the API key for these jobs. They use the key KB's own `.env` already has; Kern keeps its own credential for `/api/v1/inventory`.

## Rules the loop follows

1. Deterministic first: a phrase HA can match goes to KB or HA, never to a model.
2. A new sentence ships with a test that it matches (`ha/test_sentences.py`) and with the negative cases that must stay with Kern ("yes", "cancel that", "what's the weather tomorrow").
3. A spoken question never changes stock ("are we low on X" asks; it must not mark X low).
4. The corrector rewrites only with evidence and is scored on the synthetic set before and after every change (`ha/parakeet/eval_corrector.py`): a change may not add a wrong rewrite.
5. Nothing in git comes from the household's transcripts, names or audio. Fixtures are synthetic.
6. Every job that talks to KB or HA sends the key and token it should, and stops with a clear message (exit code 2 = key, 3 = KB, 4 = HA) rather than carrying on with an empty answer.

## Not decided here (owner)

- Whether to give HA-config its own repo and move weather/household/learned sentences out of KB.
- Whether Kern exposes its voice-turn log for the phrase report (the endpoint above).
- Whether to switch the key on at all: the jobs are ready for it, nothing is switched.
