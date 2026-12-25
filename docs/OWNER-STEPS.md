# Owner steps (WS1, 2026-12-18). Nothing here has been run.

## Move the nightly dump off the plain root disk

Today the cron job writes unencrypted `.sql.gz` to `~/kitchen/backups` on the G9 root filesystem (not the
LUKS volume), 30 days, with an `ssh avrana` copy that only works if the G9 has a key for it.

1. `sudo install -d -o cody -g cody -m 700 /srv/kern/backups/kitchen-brain`
2. Move the old dumps and the webhook: `mv ~/kitchen/backups/kitchen-brain-*.sql.gz /srv/kern/backups/kitchen-brain/`
   and `cp -p ~/kitchen/backups/.ha-webhook /srv/kern/backups/kitchen-brain/` (the script also finds the old
   webhook path). Deleted root-disk files are not wiped from the SSD; the move protects new dumps.
3. Optional encryption: `sudo apt install age`, put your PUBLIC age recipient (`age1...`, one per line) in
   `/srv/kern/backups/kitchen-brain/.age-recipients`. New dumps become `.sql.gz.age`; the host cannot read them.
   Keep the private key off the G9. Restore (tested, with checks before it touches anything):
   `sh ops/restore-db.sh --file FILE --identity KEYFILE --container kitchen-brain-db-1 --user brain --db kitchen_brain`
   into an empty database (`--force` to load into a non-empty one). A dump that `pg_dump` cut short is no longer kept
   as good: the script exits non-zero and writes nothing. Full runbook: the Kern repo's `docs/runbooks/backup-and-restore.md`.
4. The cron line stays as it is. Check tomorrow: `ls -l /srv/kern/backups/kitchen-brain` (mode `-rw-------`)
   and `~/kitchen/backups/backup.log` has no WARNING line.
5. Off-box copy: every night the dump is copied to `avrana:backups/kitchen-brain/` as before (set
   `KB_BACKUP_COPY_TO=host:dir`, or `none`). Without an `.age-recipients` file the copy is the plain dump;
   with one, only the encrypted file is copied, never a plain one.
6. The Kern repo's encrypted B2 job (`ops/g9/backup`) can also back this database up once enabled; then
   this script is the second copy.

## Scoped API keys (when you turn `BRAIN_API_KEY` back on)

Set `BRAIN_API_KEY` (household master key, still what the Kroger connect page asks for) and put in a 0600
file named by `BRAIN_SCOPED_KEYS_FILE` lines of `name=scope=key` (key at least 16 random characters):

```
ha=write=<random>          # Home Assistant voice (writes, trusts the X-Who it is given)
kern=write=<random>        # Kern (names the person it acts for in X-Who)
dashboard=read=<random>    # anything that only looks
cody-phone=person=<random> # a phone: X-Who is forced to "cody-phone"
```

The compose file now passes `BRAIN_SCOPED_KEYS_FILE` through (it did not before, so the file was ignored). A read key
can look at lists, stock, recipes and events (without who) only; it cannot download `/api/v1/export`, receipts, photo scans, prices, the Kroger account or the diet (table: `docs/read-keys.md`); use the household key or a `write` key for those. Request bodies are
capped at 2 MiB everywhere. The Kern repo's `ops/rotate/rotate-kb-keys.sh` does all of this for you (`lock-the-door --yes`,
`person NAME --qr`, `kern`): see that repo's `ops/rotate/README.md`. **Every phone and Home Assistant needs its key before
the door is locked.**

Undo: unset the variable; behaviour returns to the single household key (or open while the key is off).

**Kern's key must be scope `write`.** Kern names the person it acts for in `X-Who`. A `person` key would
overwrite that with the key's own name (every Kern write would be stored as that person and "added by Kern"
would never appear); a `read` key gets 403 on every write, which Kern reports as "can't reach the kitchen list".
Use `kern=write=<random>` as above (or the household key). Tests: `tests/keys.rs`.

## Product facts from the internet are OFF (opt in if you want them)

Kitchen Brain no longer looks products up online unless you set `ENRICHMENT=on` in its environment (the container only sees variables listed under `environment:` in `docker-compose.dev.yml`: add `ENRICHMENT: ${ENRICHMENT:-}` there first, then the
compose `.env` line works). With it on, a background loop sends one product barcode at a time (GTIN only, no names, no
quantities, no household info) to `world.openfoodfacts.org`, and to `api.nal.usda.gov` only if you also set
`FDC_API_KEY`. Headers: `User-Agent: KitchenBrain/<version> (self-hosted household pantry; barcode lookups
only)` plus the standard `Accept`/`Host`; the FDC key goes in `X-Api-Key`. Those sites can see the server's IP
and the barcodes asked. Nothing else in Kitchen Brain changes with it off; the facts are just absent.
Details: `docs/products.md`.

## Receipt time zone

Receipts with a local time use `KB_TZ` (default `America/Los_Angeles`; the compose file passes it only after you add `KB_TZ: ${KB_TZ:-}` under `environment:`, see the deploy doc, Stage 1). Set it if the house is elsewhere. The phone app now
shows receipt days in that same zone (it reads it from `/api/v1/kern`), not the phone's own.

## Deploying this release

Staged commands with checks and rollback: the Kern repo's `docs/deploy/2026-12-19.md`.
