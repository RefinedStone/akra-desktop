# PR creation offer: observation, decision and registration (#2819)

Plan 20 §6.1, first vertical slice. A pull request that a client (Desktop) turn creates with
`gh pr create` becomes one offer in the attention list: "PR #123 이 만들어졌습니다. Akra PR 흐름에
등록할까요? [등록] [이번만 무시]". The person decides; the kernel records the decision once.

## Flow

1. **Observation (Gateway).** `TurnActivityTracker` reads `item/completed` only for turns that this
   connection started with `turn/start` (the same rule as #2818). The item must be a completed
   `commandExecution` with `exitCode` 0. `item.command` is wrapped by the shell
   (`/bin/zsh -lc '…'`), so the adapter uses `commandActions[].command` and only when there is
   exactly one action. It rejects shell meta characters (``; & | ` $ ( ) < > \ * ? ~ # ! { }``,
   newlines) and unbalanced quotes, splits single and double quotes, and requires argv to start
   with `gh pr create`. The last non-empty output line must be one canonical
   `https://github.com/<owner>/<repo>/pull/<n>`, and no other line may contain `github.com/`.
   `startedAtMs` is rounded down and `completedAtMs` up to seconds. `agentMessage` items are never
   parsed: model answer text cannot open an offer.
2. **Correlation (composition worker).** One FIFO worker off the relay loop reads the host evidence:
   the canonical worktree root of the command folder (`git rev-parse --show-toplevel`), which must
   equal the worktree root of the conversation folder (else no offer), its branch and HEAD
   (`GitRepositoryStateAdapter`), the repository
   from the configured push remote, and `GET /repos/{repo}/pulls/{n}` (state, `created_at`,
   head repository/ref/SHA, base ref). The domain rules from #3229 decide; GitHub `created_at` may
   differ from the command interval by at most 5 seconds of clock skew.
3. **Offer (kernel).** The worker sends `PrCreationObserved` to the already running kernel of the
   folder. `PrCreationOfferService::observe` inserts one row keyed by (repository, PR number). A
   replay hits the key and records nothing. A new row records `pr_creation_offered`. The attention
   query projects pending rows as `pr_creation_offered` items (subject `pull_request`,
   id `<repo>#<n>`, revision = row revision, `expires_at` = offer time + 600 s). A later observation
   of the same PR reopens a row only when it is `evidence_changed` (new revision); `ignored` and
   `registered` stay terminal.
4. **Decision.** `decide_pr_creation_offer {repository, number, revision, decision}` with
   `decision` `register` or `ignore_once` is a keyed, recorded runtime command. A finished offer
   changes nothing and answers its current state (`changed: false`), so a second window sees
   `registered`, `ignored`, `expired` or `evidence_changed`. A different revision of a pending offer
   rejects as `decision_superseded`. `register` is two steps: the kernel admits and records the
   command, a worker reads the worktree, GitHub and the review mode, and the kernel thread then runs
   one SQLite `Immediate` transaction that checks the revision, applies the domain decision, updates
   the row (`revision + 1`) and inserts one `pr_flow_registrations` row. The kernel thread runs no
   git, network or subprocess call. A failed read fails the command without a change. When the same
   worktree and PR branch have a new pushed commit (PR open, same base, PR head = worktree HEAD),
   the offer is revalidated: the row takes the new HEAD and a new deadline, nothing is registered,
   the result is `revalidated` with the new revision, and the kernel records a new
   `pr_creation_offered`. Other changed evidence closes the offer as `evidence_changed`. The kernel
   records `pr_creation_offer_resolved` (`ignored`, `expired`, `evidence_changed`, `registered`).
5. **Registration.** "등록" is the durable registration row plus one run of the existing defensive
   PR review (`PrReviewService::poll`) on a background worker. Its journal already deduplicates per
   repository, PR and head. The registration row stores `review_status`; the kernel writes it with
   `UPDATE … WHERE review_status IS NULL` before it starts the review, so a review starts at most
   once. When the kernel starts, a worker finds registrations without `review_status` (a stop
   after the transaction), starts their review once and records the resolved event. When PR review
   mode is off nothing is reviewed and the result says `review: review_off`. No PR-validation queue item is created; CI watch and post-merge
   verification are not part of this slice.
6. **Expiry.** The kernel host cycle closes due pending offers about every 5 seconds and records
   `pr_creation_offer_resolved` with `expired`.
7. **Desktop.** `PrCreationOfferActions` renders [등록] [이번만 무시] on the current kernel's item.
   Both buttons are disabled while a decision is in flight. The idempotency key is
   `pr-offer:<item id>:<revision>:<decision>:<attempt>`. When the part between `pr-offer:` and the
   attempt is longer than 100 characters, its SHA-256 replaces it, because the kernel refuses a key
   above 128 characters. A double click or a resend uses the same key and runs once.
   After a failure the attempt number goes up, so pressing again executes again.
   A replay answer has no result; Desktop then sends once more with the next attempt and shows the
   state the kernel answers, never an assumed "등록됨". The card shows the kernel state (등록됨,
   무시함, 만료됨, 변경됨). `revalidated` and `decision_superseded` re-read the list; the answer
   belongs to its revision, so the new revision shows the buttons again. `recorded` events whose
   kind starts with `pr_creation_` refresh the attention list.

## Storage

`<runtime>/pr-creation-offers.sqlite3` per repository (`delegation_runtime(workspace)`):

- `pr_creation_offers(repo COLLATE NOCASE, pr, status, revision, expires_at, content, updated_at,
  PRIMARY KEY(repo, pr)) WITHOUT ROWID`; status changes use `UPDATE … WHERE revision = ?old`.
- `pr_flow_registrations(repo, pr, head_sha, base, thread_id, registered_at, review_status,
  PRIMARY KEY(repo, pr))`.

Rows are not deleted (one per PR). The attention read resolves the runtime directory read-only and
does not create the file.

## Evidence

| Criterion | Test |
| --- | --- |
| Replay and duplicate clicks do not duplicate offers or executions | `sqlite_pr_creation_offers::tests::{replay_keeps_one_row_and_reopen_restores_state, two_connections_race_and_exactly_one_registers, a_registration_claims_its_review_once_across_connections}`; `pr_creation_offer::tests::{replayed_observation_keeps_one_offer, double_register_registers_and_reviews_once_and_answers_the_real_state, a_failed_read_changes_nothing_and_a_retry_registers, a_registration_without_a_review_start_recovers_once}`; kernel simulation `kernel_simulation_offers_a_created_pr_once_and_registers_once` (same key `Replayed`, other key answers `registered` unchanged, failure then new-key retry registers) and `kernel_simulation_finishes_a_registration_that_stopped_before_its_review`; Vitest `prCreationOfferDecision.test.ts`; e2e `desktop/test/e2e/pr-creation-offer.mjs` (double click, failed register retries with a new key, replay without result shows the real state) |
| Accept, ignore-once and expiry are recorded; evidence change revalidates | `pr_creation_offer::tests::{ignore_then_register_answers_ignored_and_stays_terminal, expiry_is_recorded_once, a_new_pushed_commit_revalidates_and_a_second_register_registers_the_new_head, a_closed_pr_closes_the_offer_and_a_later_observation_reopens_it, review_off_registers_without_reviewing}`; domain `{a_new_commit_on_the_same_pr_branch_reopens_the_offer_without_intent, revalidation_refuses_closed_pr_other_branch_base_or_unpushed_head, only_an_evidence_changed_offer_reopens_from_a_new_observation}`; `sqlite_pr_creation_offers::tests::{expiry_is_recorded_once_and_only_after_the_deadline, only_an_evidence_changed_row_reopens_with_a_new_revision_and_deadline}`; simulation records `ignored`, `registered`, `expired` and the revalidated `pr_creation_offered` (revision 2); e2e `ignore_once` and expired card |
| Never offer from model answer text alone | `turn_activity::tests::only_this_clients_pr_create_command_is_observed_and_never_answer_text`; `pr_creation_offer::tests::a_command_outside_the_conversation_worktree_or_without_pr_url_is_not_evidence`; `pr_command::tests::{the_real_command_shape_becomes_one_observation, uncertain_commands_and_outputs_are_not_observations, a_prose_url_in_the_last_line_is_left_for_the_domain_to_reject}` (codex-cli 0.172.0 item shape); domain `prose_other_commands_failed_and_unknown_exit_are_not_evidence` |

The real `item/completed` shape was captured from codex-cli 0.172.0 on 2026-12-08 with echo
stand-ins; no model turn, GitHub write or real account was used by the tests.

## Limits

- Observations are dropped when no kernel runs for the folder, when the Gateway connection that
  started the turn closes first, or when the worker cannot read GitHub (no credentials, network).
- The normalizer misses unusual forms by design: compound commands, `gh` aliases, environment
  prefixes, `--web`, escaped characters and output with other GitHub URLs. A missed PR gets no offer.
- A stop after `review_status` is written but before the resolved event is recorded loses that
  one event; the registration and review stay. A shutdown while a register read is in flight drops
  the held answer; the command stays received without an end, and a resend with a new key answers
  the current state.
- [이 저장소는 항상 등록], CI watch, review follow-up and post-merge verification (plan 20 §6.1
  steps 4–5) are not implemented. Offers from Desktop decisions on other repositories in the fleet
  view require opening that repository first.
