# kern-jobs credential: KB and Kern share one token today (release note)

**Status (2026-12-19):** Kitchen Brain (`src/jobs.rs`, receipts) and kern-core (`tasks.rs`, member tasks) both call the one
kern-jobs service with the **same bearer token** (`KERN_JOBS_TOKEN_FILE` on each side). kern-jobs
(`sprint/s3b-jobs` 1b5c282, `src/config.rs`) reads exactly one token and has no notion of "which client": it trusts its single
caller, and per-member privacy is enforced by Kern core (it sets `owner` and filters). So:

* kern-jobs cannot tell KB from Kern core, and a process holding the token could create jobs with any `owner` and read
  any job (`GET /v1/jobs`, `GET /v1/jobs/{id}` return results).
* The token is a household-internal secret on one box: kern-jobs listens on loopback or the Docker bridge gateway only
  (`KERN_JOBS_ADDR` is refused otherwise). The exposure is a compromised KB or Kern container, not the network.

**Decision: not split in this release.** A split needs kern-jobs to accept more than one token and to attach a client
identity to each, which is a Kern-side change (`services/kern-jobs/src/{config,api}.rs`); KB cannot do it alone and the
Sprint 3B rules keep kern-jobs closed to us. KB is ready for it, with no code change:

* KB reads its token from its own file, `KERN_JOBS_TOKEN_FILE`. When kern-jobs issues KB a second token, point that
  variable at a different file (a separate Docker secret / mount) and rotate.
* KB's `POST /v1/jobs` body is exactly `kind`, `requestId`, `input`, `deadlineSecs` (`tests/jobs_contract.rs`
  `the_post_body_is_exactly_what_kb_may_send`): never `owner`, `priority` or `limits`.

**Ask for Kern (lead):** `KERN_JOBS_TOKENS_FILE` (or a second `KERN_JOBS_TOKEN_FILE_KB`) naming per-client tokens, each with a
role. A `plain` (KB) token: forced `owner = null`, may only create `receipt_extract` and `phrase_suggest` and read or
cancel jobs it created (jobs with no owner); an `owner-aware` (Kern core) token: today's behaviour. Add a contract test
that a `plain` token cannot set `owner` and cannot read an owned job (403), and put the role in the audit/log line.

**Until then (deploy):** give the KB container only the token file it needs (mounted read-only, mode 0600), do not
publish port 8710, and rotate the token with the other Sprint 2 rotation kits if either container is ever suspected.
