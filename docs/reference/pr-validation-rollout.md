# PR Validation Rollout and Rollback Runbook

[한국어](../ko/reference/pr-validation-rollout.md)

This runbook covers post-merge observation, Planning Queue remediation, and the approved
`dev → confirmed main → prerelease` policy. The tiered policy was approved and applied on
December 1, 2026; see [PR #3081](https://github.com/RefinedStone/akra-desktop/pull/3081) and the
[rollout record](../validation/ci-branch-rollout-20261201.md).
This document records that decision; it does not authorize another Ruleset change.

## Runtime Modes

The repository-local `akra.prValidationMode` setting accepts only these values:

| Mode | Provider observation | New Queue admission | Durable history |
| --- | --- | --- | --- |
| `off` | stopped | blocked | retained |
| `observe` | enabled | blocked | retained and updated |
| `remediate` | enabled | enabled for typed actionable findings only | retained and updated |

An unset value defaults to `observe`. Set the intended value from the canonical repository; for
example, to pause new remediation admission:

```text
git config --local akra.prValidationMode observe
```

**The setting is read when the owning services are constructed, not on every poll or Admin
request.** The [production composition](../../src/composition/production.rs) reads it separately
for the scheduler and for the Admin query/command services. After changing it, normally stop and
restart the process or processes that own both compositions for this repository. Recreate both
compositions; refreshing an Admin page or restarting only a separate Admin server does not
reconfigure an existing scheduler.

Verify that both owners restarted with the intended repository configuration, then read a fresh
Admin Validation Rail/board snapshot. Its fields must agree with the intended mode:

| `schedulerMode` | `rollout.stage` | `rollout.observationEnabled` | `rollout.queueAdmissionEnabled` |
| --- | --- | --- | --- |
| `off` | `off` | `false` | `false` |
| `observe` | `shadow` | `true` | `false` |
| `remediate` | `remediation` | `true` | `true` |

These [Admin fields](../../crates/ports/src/application/port/inbound/pr_validation_query_port.rs) project the
mode captured by the query service; they alone do not prove that a separate scheduler restarted
or that provider polling is healthy. Confirm the scheduler restart as well. Existing Queue work
and durable history remain; changing this setting does not change GitHub branch protection.

## Current CI Contract

| Stage | Required evidence | Admission/result |
| --- | --- | --- |
| Feature PR → `dev` | `Dev PR Checks` / `Dev Gate` on the current PR | Selected pre-merge validation; the plan records deferred checks |
| `dev` after merge | `Dev After-Merge` / `Post-Merge Gate` on the fixed source SHA | Cumulative validation from the last compatible successful ancestor; a new dev HEAD cancels an older running check |
| Confirmed `main` | Successful after-merge run, its bound evidence, and publisher checks | Publish the validated exact SHA without a new merge/rebase commit; failure or cancellation leaves the last confirmed main intact |
| Fixed `promote/*` candidate → `prerelease` | Full `Native PR Checks` / `CI Gate`, bound to main source P, prerelease base B, and candidate C | Merge the reviewed fixed candidate; prerelease push only warms build caches |

A `Dev Gate` success does not claim complete platform or E2E coverage. Promotion retains full
validation. `Fast Gate` is not the required context in any of the four current Rulesets.
The [branch strategy](ci-branch-strategy.md) defines cumulative baselines, latest-attempt handling,
exact-SHA publication, and promotion. Default branch and tag-release basis remain `prerelease`.

PR validation requires `Post-Merge Gate` only when a workflow file of the merged commit names it. In a
repository without that gate, the observed checks and workflow runs decide the result.

## Current Rulesets and Decision Record

The [public API readback](../validation/artifacts/ci-policy-readback-2026-12-07/rulesets.json) was
captured on **2026-12-07 at 12:07:41 KST** (03:07:41 UTC) for
`RefinedStone/akra-desktop`, repository ID `1201646585`, against source commit
`b242f4a28f53d1ebce9138defbc2d871929db841`. It contains the four full Rulesets and effective rules
for all three branches. These are GET observations, not an atomic policy transaction or an apply
record.

| Ruleset | Scope | Required context / strict up-to-date | Merge/update restriction | Bypass |
| --- | --- | --- | --- | --- |
| `28448247` Protect dev integration | `refs/heads/dev` | `Dev Gate` / `false` | PR; squash or rebase | none |
| `28447395` Main publisher only | `refs/heads/main` | no status rule in this Ruleset | restrict updates | `DeployKey`, `actor_id: null`, `always` |
| `28448248` Main confirmed history | `refs/heads/main` | `Post-Merge Gate` / `false` | deletion and non-fast-forward prohibited | none |
| `20411125` Protect prerelease delivery | `refs/heads/prerelease` | `CI Gate` / `true` | PR; merge commit only | `RepositoryRole/5`, `pull_request` |

All four are active branch Rulesets with no ref exclusions. Every required status is bound to
GitHub Actions App `15368`, with `do_not_enforce_on_create: false`. Dev and prerelease also prohibit
deletion and non-fast-forward updates. Both PR rules require resolved review threads and dismiss
stale reviews, with zero required approving reviews; the full API parameters are in the readback.

The main publisher exception applies to the repository's write deploy-key class, not one key ID.
The approved deployment maintains one write deploy key, held only by the `main-confirm`
environment. It does not bypass the separate main history/status Ruleset. The prerelease
`RepositoryRole/5` exception is limited to `pull_request` mode. Neither exception authorizes a
routine bypass; preserve the branch-specific actors when restoring approved policy.

The [November 29 Fast Gate-only proposal](../plan/fast-gate-transition-proposal.md) and its no-go
timing evidence are historical. The December 1 approved alternative superseded that proposal
with tiered validation; it did not establish that the old Fast-only performance thresholds passed.
The one-time initial branch alignment in the rollout record is not ongoing force-push permission.

## Evidence Collection

For the current policy, record the PR/head and `Dev Gate`, then the authoritative after-merge
run ID/attempt and exact source/tree SHA, policy digest, plan, baseline, required lane outcomes,
and `dev-after-evidence` artifact. Link the publisher result and confirmed main SHA. For promotion,
also retain P/B/C bindings, the candidate tree check, and the full `CI Gate` result. Use the
[branch strategy](ci-branch-strategy.md) recovery procedure; do not mix artifacts from different
attempts or count a diagnostic dispatch as a PR required-check result.

The [legacy collector](../../scripts/pr-validation-rollout-evidence.mjs) queries PR and push runs
from the **same workflow**, defaults to `native-pr-checks.yml` and `prerelease`, and pairs each
merged PR with its own push run. That is the historical contract, not the current tiered pipeline.
Changing only `--base dev` or `--workflow` cannot validate today's split workflows, cumulative
baselines, or cancelled intermediate heads. Do not use it to certify this policy or overwrite the
August artifacts. A current measurement collector needs those stage and provenance boundaries
before it can report comparable performance or readiness.

The new Ruleset readback verifies policy state only. It records no new runtime-mode change,
canary execution, seven-day/30-PR observation window, or p50/p95 improvement.

## Canary Policy

- A production success canary follows an ordinary reviewed dev PR through the exact validated
  dev source SHA and successful `Post-Merge Gate`, then checks publication of that SHA to main.
  A prerelease promotion additionally needs the fixed candidate's full `CI Gate`.
- Failure canaries belong in the application/Admin debug harness or a disposable test repository.
  Never merge an intentionally broken canary into production dev or prerelease.
- Select `remediate` only with applicable runtime rollout evidence marked
  `ready_for_remediate`, then restart and verify both owners as above. Historical collector
  readiness is not new evidence for the tiered CI policy.
- Further changes to a required context or bypass actor need a separate explicit approval.

## Rollback

1. Pause new merges and promotions while assessing a CI-policy incident. Preserve the last
   confirmed main and the affected source/run/attempt evidence.
2. If remediation admission must stop, set `akra.prValidationMode` to `observe`, normally restart
   both the scheduler and Admin query/command owners, and verify `observe / shadow / true / false`.
   Until those owners are reconfigured, the setting alone does not stop an existing runtime.
   To stop provider observation too, use `off` and verify `off / off / false / false`.
3. Existing remediation tasks remain ordinary Planning Queue work. Cancel or acknowledge them
   through the typed application workflow; retain validation records, findings, and correlation.
4. For an authorized policy restoration, restore the approved branch-specific contract above:
   dev `Dev Gate` without bypass; main publisher restriction plus `Post-Merge Gate` history
   protection without a history bypass; prerelease strict `CI Gate`, merge-only PRs, and its
   existing PR-mode actor. Re-read the Rulesets and effective branch rules before resuming.
   This runbook does not grant a new actor, protection disable, or force-push exception.
5. Repair product or workflow defects through a fix/revert PR to dev, validate the new SHA, and
   promote through the normal path. Do not force main backwards. Preserve each active record's
   versioned expected context until it settles or is explicitly acknowledged.

## Historical Rollout Evidence and Future Approval

The August rollout evidence is
[`post-merge-validation-rollout-2026-08-10`](../validation/artifacts/post-merge-validation-rollout-2026-08-10/README.md).
The read-only approval packet is
[`admin-pr-validation-approval-package-2026-08-11`](../validation/artifacts/admin-pr-validation-approval-package-2026-08-11/README.md).
Its API snapshot found `CI Gate` and zero bypass actors on prerelease **at that time**. It made no
protection write and separated nine projected-only matching PRs from one actual stable Fast Gate
run. Preserve those observations; they are not the current Ruleset or a fresh performance sample.

Any future policy proposal needs a dated current-policy readback, applicable measured gate latency
and after-merge failures/cancellations, exact-SHA canary evidence, runtime false-actionable,
duplicate, stale, lease, phase and quota data, and an explicit rollback/actor decision.
Do not present the superseded Fast-only acceptance thresholds as measurements completed by the
December 1 rollout or this documentation update.
