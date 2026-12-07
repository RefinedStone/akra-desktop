# Fast Gate transition proposal for prerelease

**Status: historical proposal, superseded by the approved December 1, 2026 tiered policy.**
[PR #3081](https://github.com/RefinedStone/akra-desktop/pull/3081) and the
[rollout record](../validation/ci-branch-rollout-20261201.md) establish the adopted alternative:
`Dev Gate` before dev integration, cumulative `Post-Merge Gate` before exact-SHA main publication,
and full `CI Gate` for a fixed prerelease promotion candidate. The
[current runbook](../reference/pr-validation-rollout.md) and
[December 7 readback](../validation/artifacts/ci-policy-readback-2026-12-07/rulesets.json) describe
current rules and rollback. No current Ruleset requires `Fast Gate`.

**Historical decision requested (November 29):** Review the Fast-only transition design for
[#2868](https://github.com/RefinedStone/codex-exec-loop/issues/2868).
**November 29 operational decision: no-go on the evidence below.** The owner selected a proposal,
not a Ruleset/bypass change. The observations, options, readiness limits, and conditional procedure
below retain that date's scope; they are not current operating instructions. The later alternative
did not demonstrate this proposal's seven-day/30-PR or p50/p95 acceptance criteria.

## Observed state on November 29 (historical)

A read-only GitHub API check on 2026-11-29 UTC found active repository Ruleset
[`20411125`](https://github.com/RefinedStone/codex-exec-loop/rules/20411125), `Protect prerelease
delivery`, targeting only `refs/heads/prerelease`. The effective branch rules require `CI Gate`
with strict up-to-date checks disabled. The Ruleset requires PRs, allows rebase merges, and
enforces linear history. Its only bypass entry is `RepositoryRole/5` in `pull_request` mode.
The Ruleset's `updated_at` was 2026-11-26 10:47:09 KST.
The API reports a role ID, not the people who exercised it or the owner's reason for keeping it.
The [rollout runbook](../reference/pr-validation-rollout.md) records zero bypass actors as an
**August 11 historical observation**, not the current state. [#2749](https://github.com/RefinedStone/codex-exec-loop/issues/2749)
records past merges with failing CI; those merges establish neither approval nor which actor
bypassed a particular check.

The [workflow](../../.github/workflows/native-pr-checks.yml) runs `Fast Gate` on PRs and manual
dispatch, not on pushes. Its dependencies are scope, selected Rust lint/architecture,
Node/Admin, all selected Desktop screen shards, and explicit smoke scope. `CI Gate` also waits
for selected Rust tests (including the selective Rust aggregate) and portable validation.
Those longer PR jobs already run in parallel. On production pushes, `Post-Merge Gate` evaluates
the full selected validation on the exact integrated SHA. The workflow also supports a manual
post-merge scope; do not use dispatch as production evidence. Changing the required context
does not change the workflow or `akra.prValidationMode`, which controls remediation admission.

## Observed Actions evidence

Window: 2026-11-26 00:00 through 2026-11-28 23:59:59 UTC, by workflow `created_at`; queried
2026-11-29 UTC. These are actual attempt-1 job results, not projections or latest-rerun results.
They describe the observed workflow versions, not the unmerged train. In particular, the train
includes the Windows portable PR split from [#3054](https://github.com/RefinedStone/codex-exec-loop/pull/3054);
measure again after the intended baseline lands.

### PR gate latency

From 537 `pull_request` workflow runs, take the latest in-window run per PR whose Actions
association names base `prerelease` and whose associated head SHA equals the run head SHA.
This gives 11 PRs: three on Nov 27 and eight on Nov 28. The filter excludes stacked PRs and
metadata that does not establish a matching base and head; 316 runs have no PR association.
Use the same runs for both jobs. Latency is job `completed_at` minus workflow `created_at`,
including queue time; p50/p95 use nearest rank. Only pairs where both jobs conclude `success`
or `failure` enter the main row.

| Same-run cohort | Denominator | Fast Gate p50 / p95 | CI Gate p50 / p95 |
| --- | ---: | ---: | ---: |
| Both gates reached success or failure | 11 | 39m 19s / 2h 58m 36s | 1h 37m 31s / 2h 50m 33s |
| Both gates succeeded | 8 | 25m 16s / 2h 58m 36s | 1h 18m 19s / 2h 50m 33s |

Counts: 8 both green, 2 both red, 1 Fast green/CI red, 0 Fast red/CI green. Neither gate had a
cancelled, missing, or unresolved job on these 11 selections. In the
[one disagreement](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46135217901),
the Windows portable job was cancelled; this is incomplete coverage, not evidence of a code
defect. The sampled work includes scope-only, Node/Desktop and Rust/portable runs. Runner
queues and scope mix affect both timings; at this sample size p95 is the maximum. Fast Gate
reduces median wait in this sample but does not improve the tail. The eight both-green runs
have a median paired saving of just one second by the same nearest-rank method.

| PR | Attempt-1 run ID | Fast / CI seconds | Fast / CI result |
| ---: | ---: | ---: | --- |
| 2990 | 46059467952 | 552 / 550 | success / success |
| 2993 | 46060155555 | 461 / 1247 | success / success |
| 3000 | 46061836801 | 8513 / 9515 | failure / failure |
| 2997 | 46135217901 | 2307 / 4865 | success / failure |
| 3001 | 46141934232 | 1516 / 9711 | success / success |
| 2991 | 46143624625 | 10148 / 9181 | failure / failure |
| 3007 | 46144233073 | 10716 / 10233 | success / success |
| 3023 | 46148681134 | 7842 / 8448 | success / success |
| 3021 | 46149761884 | 5023 / 4699 | success / success |
| 2992 | 46168473523 | 958 / 959 | success / success |
| 2999 | 46187315830 | 2359 / 5851 | success / success |

### Production Post-Merge Gate

Take all `push` runs on `prerelease` and keep the latest in-window run per exact `head_sha`.
All 146 runs were distinct SHAs and had only one attempt. This is a census of observed push
evidence SHAs, not all merged PRs; a push run is not proof of a one-to-one PR association.

| UTC creation date | Push SHAs | Success | Failure | Cancelled | Missing or other unresolved |
| --- | ---: | ---: | ---: | ---: | ---: |
| Nov 26 | 80 | 23 | 42 | 15 | 0 |
| Nov 27 | 66 | 8 | 46 | 12 | 0 |
| Nov 28 | 0 | 0 | 0 | 0 | 0 |
| Total | 146 | 31 | 88 | 27 | 0 |

The gate failure rate is **88 / 119 = 74.0%** among conclusive gate outcomes. Cancellations
are **27 / 146 = 18.5%**, excluded from the failure denominator, not counted as success.
Use the named job conclusion rather than the workflow conclusion: 39 failed gates came from
workflows marked cancelled. A failed gate can include dependency cancellation as well as
test failure, so 74.0% is not a product regression rate or an estimate of how many failures
Fast Gate would have admitted. Failure and recovery need separate cause and SHA tracking.

[PR #2985](https://github.com/RefinedStone/codex-exec-loop/pull/2985) provides a historical
production success: [run 46058013941](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46058013941)
has a successful named gate on `b3717bb70fa5bcb86507cc1a6d3f01248b065427`, the exact rebase
merge SHA. This confirms evidence routing, not sustained recovery. The
[last push in the window](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46058516076)
failed Post-Merge Gate. No rerun or linked fix is established for that SHA in this window;
the earlier green SHA does not close the later failure.

To reproduce, page the read-only GitHub endpoints below with `per_page=100`.
Use `created=2026-11-26T00:00:00Z..2026-11-28T23:59:59Z`. Sort by `(created_at, id)` before
selecting the latest run in each group. Read the exact job names from attempt 1, including
`cancelled` and missing statuses. API core usage after evidence collection was 178/5,000
(3.56% of the current rate-limit window, not an isolated request count).

```text
GET /repos/RefinedStone/codex-exec-loop/actions/workflows/266083977/runs?event=pull_request
GET /repos/RefinedStone/codex-exec-loop/actions/workflows/266083977/runs?event=push&branch=prerelease
GET /repos/RefinedStone/codex-exec-loop/actions/runs/{run_id}/attempts/1/jobs
GET /repos/RefinedStone/codex-exec-loop/pulls/2985
GET /repos/RefinedStone/codex-exec-loop/rulesets/20411125
GET /repos/RefinedStone/codex-exec-loop/rules/branches/prerelease
```

## Options and recommended policy

| Option | Required context | Bypass treatment and expected behavior |
| --- | --- | --- |
| Hold and observe **(now)** | `CI Gate` | Leave `RepositoryRole/5` untouched. Ordinary actors cannot merge with CI pending or red; the existing PR bypass remains an exception. Keep observing Fast Gate. |
| Require Fast Gate **(preferred future target)** | `Fast Gate` only | Separately approve removal of `RepositoryRole/5` from this Ruleset. A normal PR with Fast Gate green is eligible once other rules pass, even if full CI is pending or red. A failed, missing, or cancelled Fast Gate should block admission for everyone subject to the effective rules. |
| Require Fast Gate but retain an exception | `Fast Gate` only | Separately approve exactly the actor, mode, scope, incident criteria and expiry. With `RepositoryRole/5` retained, its members can still bypass via PR when Fast Gate is not green. Retaining it does not deliver uniform enforcement. No new or broad actor is proposed. |

Requiring both contexts still waits for `CI Gate`; it is not the proposed latency transition.
Do not require `Post-Merge Gate` on PRs. Keep `CI Gate` visible on
PRs and retain push validation to catch defects missed by Fast Gate. The trade-off is that
Rust tests or portable failures can reach `prerelease`, queue load can erase the latency gain,
and absent evidence can leave a bad integration undetected. Follow-up remediation is not
equivalent to preventing a bad merge.

## Readiness, authorized rollout and rollback

1. **Stay in shadow.** Refresh this packet on the intended landed workflow across at least
   seven consecutive days, with at least 30 matched PR pairs (including Rust/portable and
   Node/Desktop coverage) and 30 conclusive production pushes. Proposed review bounds:
   both-green Fast p50 at least 20% lower than CI p50, p95 no worse, Post-Merge Gate failure
   rate at most 5%, cancellations at most 5% of eligible push SHAs, and no missing gate on an
   eligible SHA. Explain PR gate disagreements and separately track cancellations, missing
   jobs, infrastructure failures and product failures. Require no unresolved integration
   regressions and a fresh successful production canary on its exact merge SHA. The current
   observations do not meet these bounds.
2. **Prove the safety net.** Attach the [runbook's](../reference/pr-validation-rollout.md#ruleset-approval-package)
   deterministic counts and API budget. Verify stable check identity, required-job failure
   propagation and exact-SHA routing. In a disposable test repository with the proposed
   policy, show Fast green with CI pending and Fast red, missing, or cancelled. Confirm the
   actual GitHub admission result using a non-bypass actor; if an exception is proposed,
   test its approved scope separately. Never merge intentionally broken code into production.
3. **Require an explicit owner decision before any live action.** Name the operator and
   post-merge incident owner, and record the change window and exact Ruleset diff in #2868.
   Approve the context switch and separately approve the disposition of `RepositoryRole/5`.
   A proposal review, observed bypass, or passing CI is not approval. Save the read-only
   before-state and confirm there are no conflicting effective branch rules or duplicate
   `Fast Gate` producers. Keep branch scope, enforcement and unrelated rules unchanged.
4. **If authorized, verify and watch.** Record the after-state and timestamp. Re-read the
   Ruleset and effective branch rules; confirm check identity, scope, unchanged rules and the
   approved actor disposition. Check merge eligibility on an ordinary non-bypass PR, then
   track the approved normal canary through its exact production SHA. For the first seven
   days, record full CI and Post-Merge outcomes and any incidents daily. Pause elective
   merges and trigger rollback on incorrect admission, missing/cancelled canary evidence
   that cannot be recovered promptly, an escaped integration defect, or a breached readiness
   limit.
5. **Rollback if authorized by the change record.** Restore required `CI Gate` first and
   remove the Fast-only requirement in the same policy update. Do not disable enforcement or
   add or re-enable any actor without separate owner approval. Re-read the API and confirm
   ordinary PRs with CI pending or red are blocked and green PRs are eligible under the
   unchanged rules. Keep failed/cancelled evidence and exact-SHA records; record the incident,
   rollback time, and recovery outcome. Restore `observe` only if remediation admission
   itself needs pausing; that local setting cannot roll back the Ruleset.

At the time of this proposal, #2868 remained open pending authorization, actual application, and
a dated readback. Those operational decisions were later recorded for the approved tiered
alternative in PR #3081 and the December 1 rollout, with the December 7 policy readback linked
above. This document preserves the rejected Fast-only evidence and procedure; it does not apply
a new policy or claim its performance criteria passed.
