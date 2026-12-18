# Owner steps (WS1, 2026-12-18). Nothing here has been run.

## Move the nightly dump off the plain root disk

Today the cron job writes unencrypted `.sql.gz` to `~/kitchen/backups` on the G9 root filesystem (not the
LUKS volume), 30 days, with an `ssh avrana` copy that only works if the G9 has a key for it.

1. `sudo install -d -o cody -g cody -m 700 /srv/kern/backups/kitchen-brain`
2. Move the old dumps and the webhook: `mv ~/kitchen/backups/kitchen-brain-*.sql.gz /srv/kern/backups/kitchen-brain/`
   and `cp -p ~/kitchen/backups/.ha-webhook /srv/kern/backups/kitchen-brain/` (the script also finds the
   old webhook path). Then `shred -u` nothing is needed: the root-disk copies are removed by `rm`, but SSD
   blocks are not wiped; the LUKS move protects new dumps only.
3. Optional encryption: `sudo apt install age`, put your PUBLIC age recipient (`age1...`, one per line) in
   `/srv/kern/backups/kitchen-brain/.age-recipients`. New dumps become `.sql.gz.age`; the host cannot read them.
   Keep the private key off the G9. Restore: `age -d -i KEYFILE FILE | gunzip | docker compose ... psql`.
4. The cron line stays as it is. Check tomorrow: `ls -l /srv/kern/backups/kitchen-brain` (mode `-rw-------`)
   and `~/kitchen/backups/backup.log` has no WARNING line.
5. Off-box copy: unencrypted dumps are copied only if `KB_BACKUP_COPY_PLAIN=1`; encrypted ones go to
   `avrana:backups/kitchen-brain/` (set `KB_BACKUP_COPY_TO=host:dir`, or `none`).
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

Undo: unset the variable; behaviour returns to the single household key (or open while the key is off).
