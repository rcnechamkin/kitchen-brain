# kern-jobs credential: Kitchen Brain has its own token

**Status (2026-12-19):** kern-jobs (Kern branch `sprint/conv-fix-jobs`) knows its callers by name. Its `KERN_JOBS_TOKENS_FILE` lists one
token file per client, for example `core:/run/secrets/kern_jobs_token_core` and `kb:/run/secrets/kern_jobs_token_kb`. Kitchen Brain is the
client **`kb`**; Kern core is `core`. This replaces the single shared token (the old note here, and the security review's M4).

What the name gives KB:

* **Its own secret.** KB reads `KERN_JOBS_TOKEN_FILE` (unchanged name, KB's side) and must be pointed at the `kb` token file only. Kern core's file
  is never mounted into KB's container, and KB's file is never mounted into Kern core. A compromised KB therefore cannot present Kern core's token.
* **A wall around jobs.** kern-jobs lets a job be read, listed, cancelled and retried only by the client that created it. KB's receipt jobs are
  invisible to Kern core, and every member's task created by Kern core is invisible to KB: `GET /v1/jobs/{id}` answers 404 exactly as for a job
  that does not exist, `GET /v1/jobs` lists only KB's own jobs (even with `?owner=`), and a `requestId` that Kern core already used is a 409.
* **Audit.** Each create, cancel, retry and hold is logged by kern-jobs as `audit client=kb ...`.

What did not change: KB's `POST /v1/jobs` body is exactly `kind`, `requestId`, `input`, `deadlineSecs` (`tests/jobs_contract.rs`
`the_post_body_is_exactly_what_kb_may_send`): never `owner`, `priority` or `limits`. `owner` stays an opaque label that only Kern core sets;
per-member privacy is still Kern core's job, and the client wall is the structural backstop between the two callers.

## Provisioning (owner-run, on the G9; never paste a token anywhere)

```sh
cd ~/kern-jobs/secrets && umask 077
openssl rand -hex 24 > token_core && openssl rand -hex 24 > token_kb && chmod 600 token_core token_kb
```

1. kern-jobs (Kern repo `ops/kern-jobs/docker-compose.yml`) mounts both files and `tokens.conf` (`core:` and `kb:` lines); see
   `docs/phase1/kern-jobs.md`, "Client tokens", in the Kern repo.
2. KB's compose `api` service mounts **`token_kb` only**, read-only, e.g. `~/kern-jobs/secrets/token_kb:/run/secrets/kern_jobs_token:ro`, with
   `KERN_JOBS_TOKEN_FILE: /run/secrets/kern_jobs_token` and `KERN_JOBS_URL` as before. No KB code or image change is needed to switch.
3. Kern core mounts `token_core` only, as its own `KERN_JOBS_TOKEN_FILE`.
4. Check from inside KB: a receipt scan still reaches the model path (`/v1/health` needs no token; a wrong token shows as HTTP 401 in KB's log and the
   receipt silently takes the deterministic path, never an error to the user).
5. Rotate one side by writing a new file and restarting kern-jobs and that client; the other client is untouched.

Also keep: do not publish port 8710; the listener is loopback or the Docker bridge gateway only.

`tests/` pin KB's side: `jobs::tests::kb_sends_the_token_from_its_own_file_and_nothing_else` (the bearer is exactly the file KB was pointed at, trimmed;
no URL, no file, an unreadable or empty file all mean "off") and the POST-body test above. The cross-service behaviour (KB cannot read Kern core's jobs) is
tested in kern-jobs itself (`tests/clients.rs`).
