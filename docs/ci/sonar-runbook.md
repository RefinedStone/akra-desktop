# Sonar advisory operations (#3090/#3091)

This independent workflow is not required for merge. A scan submission is not
a successful server Quality Gate. The step summary records source SHA,
target, mode, scan outcome and (where available from the Sonar APIs) the
compute task/analysis ID and quality status. The job log has the same record.
`COMPUTE_TIMEOUT` means the server still reported a pending or in-progress
task after three polls. `API_TIMEOUT` means a task or gate request reached
its five-second deadline. `API_ERROR` means the request failed for another
reason. `UNKNOWN` means no usable task or gate status was available.
Use the project dashboard to check the final result. The scan job has a
20-minute timeout. Compute polling is bounded and advisory.

## Recovery

- Missing mode or unsupported event: explicit skip with no auth. See
  [onboarding](sonar-onboarding.md). A fork, draft, Dependabot, or non-public
  repository must never be sent to the scanner.
- OIDC 403/404: check binding, organization OIDC setting, plan and project key.
  Never paste tokens into comments, logs, artifacts or workflow files.
- The compute task API requires Execute Analysis, even for a public project.
  The evidence step reuses the scanner's short-lived, project-scoped Sonar
  token for the exact task and analysis. It sends the token only to the fixed
  SonarQube Cloud HTTPS endpoints.
- Wrong SHA/retarget/stale run: verify current PR head and base. The workflow
  cancels earlier source-analysis runs per PR/ref and checks the live head and
  base before authentication and again after the compute poll. If the
  source changed or GitHub cannot verify it, the summary keeps the submission
  outcome and omits the server gate. A PR merged during analysis can still
  record its server gate when the same head and base are confirmed. Closing a
  PR without merging makes the result stale. Synchronize, retarget and draft/ready transitions
  keep the same PR cancellation group. Do not use the dev synthetic merge SHA
  as the analyzed PR SHA.
- Title/body-only PR edits: an `edited` event with a title or body change and no
  `changes.base` uses its own run-specific concurrency group. Otherwise eligible
  edits record `metadata-only-edit` without authentication or source upload;
  existing eligibility exclusions keep their skip reasons. These edits cannot replace
  an existing running or pending analysis. A base change, including one combined
  with body text, stays on the normal PR path; missing, null or empty `changes`
  also stays on that path. The [edited payload schema](https://github.com/octokit/webhooks/blob/aa80c24a3f55354465b8b1438d33dd5602956d0d/payload-schemas/api.github.com/pull_request/edited.schema.json)
  distinguishes these change objects. A job-only skip would be too late because
  [workflow concurrency](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency)
  can already replace the existing run. This fix does not establish a comparable
  latency baseline or billing result (#3190/#3091).
- Scanner errors: inspect separate Sonar job logs, shallow clone, analyzer
  compatibility and indexed file counts; never mark Dev Gate failed based on Sonar.
- Emergency stop: set AKRA_SONAR_MODE=disabled, cancel active Sonar runs,
  disable workflow if needed, revoke project binding/OIDC with owner approval.
  On private transition/plan change, stop before changing visibility.
  To resume after a mode-only stop, restore the last approved mode and check
  the next eligible run for successful authentication and scan submission.
- No paid plan, license, required check, branch protection or promotion policy
  changes. No stored token. Sonar failure must not block existing functional CI.
- If a required check is proposed later, require separately approved PR,
  exact check/App identity, skip/error policy and rollback drill. Keep current
  Dev Gate, after-merge evidence, Confirm Main and Promote Prerelease unchanged.

The #3091 stop drill dispatched Sonar on `prerelease` at `bd998c869d02` with
`AKRA_SONAR_MODE=disabled`. The eligibility job succeeded. GitHub skipped the
scanner and Clippy jobs, so the run performed no Sonar authentication or source
upload. The repository variable returned to `multi` at 09:25:16 UTC on
2026-12-11. [Stop drill](https://github.com/RefinedStone/akra-desktop/actions/runs/48753874444)

## Report integration decision

The native Rust lint job currently uses a synthetic merge checkout for PRs;
the Sonar workflow uses the PR head. Existing Clippy stays mandatory where
already required, but a synthetic-merge report cannot be attributed to a
different PR head, even if tree is similar. No new compilation in scan.
Manual full validation on public `dev`/`prerelease` may publish a supplemental Clippy report without a second lint call. Ordinary PR lint stays unchanged; the synthetic merge report is never imported as a PR-head result. The producer emits only normalized tracked Rust primary diagnostics, with raw Cargo JSON kept in a temporary file and deleted. It seals successful results with run/attempt/SHA/tree, toolchain, flags, package scope and SHA-256; failed, cancelled or malformed results are not published. The scanner accepts explicitly selected producer run IDs on protected branch manual dispatch only. A source SHA, tree, current protected ref, workflow ID/path, successful latest attempt/job, unique artifact name, GitHub archive size/digest, ZIP allowlist and manifest/payload must all match. Reports from a synthetic PR merge, other repository, stale commit, failed or cancelled run are rejected before authentication. No report is required for ordinary branch/PR scans. Coverage is separate (#3089).

Require exact repository, source SHA AND tree, trusted workflow/run/attempt,
scope, toolchain, flags, complete status and SHA-256 before import. Do not
consume external-fork or untrusted artifacts in a privileged workflow.
Coverage must be complete for the declared scope; selected dev tests are not
workspace coverage. Keep instrumentation in an approved separate cadence.

The manual `sonar-coverage.yml` workflow runs only on public dev/prerelease
branches and can select Rust, TypeScript, or both. Rust uses the pinned
cargo-llvm-cov v0.9.2 release and SHA-256, a separate target directory, and
Linux host workspace tests with all features. TypeScript uses the matching
Vitest 5.1.0 V8 provider and the existing unit and real-git projects.
Each successful run seals normalized LCOV plus exact SHA/tree, workflow,
run/attempt, toolchain, platform, scope, suites and excluded/deferred evidence.
Windows/macOS-specific tests and Electron E2E remain unmeasured; do not
claim full cross-platform coverage. No OIDC, Sonar upload or automatic PR
instrumentation is enabled. Live producer/import verification and timing
measurements remain required.

## Rust coverage cache (#3116)

The manual coverage workflow can restore and save an isolated Rust registry
and dependency cache. The `rust_cache` input defaults to true; set it to false
for a cold comparison without restoring or saving either cache. This option
does not change the test scope, coverage flags, sealing, or import rules.

- Keys start with `akra-sonar-coverage-registry-v1-` and
  `akra-sonar-coverage-deps-v1-`. The full key binds runner OS/architecture/image,
  actual Rust/Cargo/llvm-cov versions, installed Rust components, manifests,
  lockfiles, toolchain/config files, Rust/Rustdoc flags, profile environment and
  the workspace/all-features scope. There are no broad restore prefixes and no
  native CI cache lookup or save.
- Registry data includes only Cargo registry index/cache/source and git
  dependency database/checkouts. Credentials, Cargo config and installed tools
  are not included.
- Build data is limited to the coverage target's `debug` directory. The target
  is explicitly `$RUNNER_TEMP/akra-llvm-target/llvm-cov-target`, matching
  llvm-cov's existing nested target. Profiles (`.profraw`, `.profdata`), LCOV,
  reports and sealed artifacts are not cache evidence and are not restored.
  The profile/report files normally sit outside the cached directory; matching
  extensions are also excluded recursively.
- Keep cargo-llvm-cov's default partial clean. It removes the measured workspace
  package artifacts and old coverage data, while dependency artifacts can be
  reused. No `--no-clean`, `--no-run` or `--ignore-run-fail` is introduced.
  After the successful report is sealed and uploaded, explicit package-scoped
  `cargo clean` removes workspace artifacts before a dependency cache is saved.
  A cleanup failure prevents saving the target cache.
- The upstream behavior was checked at cargo-llvm-cov v0.9.2,
  commit [d1951151](https://github.com/taiki-e/cargo-llvm-cov/blob/d19511510348ec11cd3e6b6870fd0b582e4f6db1/src/clean.rs).
  `clean --profraw-only` would not remove old profdata; the
  [report path](https://github.com/taiki-e/cargo-llvm-cov/blob/d19511510348ec11cd3e6b6870fd0b582e4f6db1/src/report.rs)
  can reuse old profdata when no new profiles exist. This workflow retains the
  default cleanup rather than relying on that partial command.
- A registry entry is saved only at or below 512 MiB, and a dependency entry
  only at or below 1,536 MiB, measured as regular file lengths after workspace
  cleanup. Oversized/empty entries are skipped without deleting existing
  caches. Saves require successful coverage sealing. Cache failures fall back
  to ordinary compilation; test or sealing failures remain failures.
- GitHub cache storage is shared by every workflow in the repository.
  Separate names do not reserve capacity or prevent native cache eviction.
  Immediately before saving, the workflow reads repository cache usage again.
  A conservative 10 GiB policy ceiling reserves 512 MiB headroom for native
  CI. Both eligible missed entries must fit together using their uncompressed
  file sizes; unavailable usage or an unknown restore outcome does not admit
  a save. Existing cache hits are not saved again. The decision is recorded in
  `saveAdmission`. This is an admission check, not a storage reservation:
  concurrent workflows and archive overhead can still affect eviction. Before/
  after usage snapshots remain observational. No cache deletion, quota increase
  or billing setting change is performed.

The separate `sonar-rust-cache-<run>-<attempt>-<sha>` artifact records the
contract digest, keys, hit/miss/disabled/error outcomes, save admission/outcomes, entry
sizes/caps, workspace cleanup and seal status, repository usage snapshots, and
the instrument command's monotonic elapsed time and exit code. The existing
`scripts/ci-performance.mjs` measures the command; it does not convert a failed
test into success. Missing measurements stay null. The LCOV artifact name,
manifest flags and exact-SHA import procedure remain unchanged.

### Avoid a known cache miss before dispatch

When the coverage namespace is empty, download the `sonar-rust-cache-…` artifact
from a successful protected-branch measurement with **both** restore misses
and both entries eligible. Use an exact artifact name from the relevant run,
not whichever artifact happened to download first. In the repository checkout,
pass its `cache.json` and a fresh usage snapshot to the read-only preflight:

```bash
(
  set -e
  usage="$(mktemp)"
  trap 'rm -f "$usage"' EXIT
  gh api repos/RefinedStone/akra-desktop/actions/cache/usage > "$usage"
  node scripts/sonar-cache-admission.mjs --preflight /path/to/cache.json "$usage"
)
```

The command records the previous measurement's SHA, run, attempt and contract
digest alongside the present usage, estimated entry size and additional free
bytes. Exit 0 (`fits-snapshot`) only means both measured entries fit **this
snapshot**; exit 2 means they do not fit or usage is unavailable. Invalid or
incomplete measurement evidence exits 1. Do not launch a pair merely because
the command ran: recheck that the planned run's runner/toolchain and inputs are
comparable and the space is still available. The real workflow checks admission
again after coverage is sealed. Preflight neither reserves capacity nor tests
a restore, and it does not make any cache, workflow or billing changes.

### Acceptance still required after merge

This change implements the cache path; it does **not** provide new hosted
cache-hit/miss timings or complete #3116. On the same protected source SHA and
runner/toolchain cohort, record one cold run (`rust_cache=false`), the first
cache-enabled run, and a later run that actually restores the saved entries.
Reuse existing suitable runs and stop repeating once the uncertainty is
resolved. Compare instrument time with the historical 1,050-second observation,
keeping runner/image/cache differences visible; it is not a matched baseline
by itself.

Verify that each run freshly seals its own SHA/tree/scope/flags and passes the
unchanged report verifier. Record which entries were saved or skipped,
compressed cache sizes from Actions, repository usage, and any native-cache
eviction or loss of hits. Entry caps bound a single save, not total historical
namespace usage. Do not claim a speedup or no native-cache impact from local
syntax checks or a cache hit alone.

### Measured result (2026-12-08)

Two successful hosted runs on `dev` (ubuntu-latest, Rust 1.95.0,
cargo-llvm-cov 0.9.2):

| Run | Source | Cache | Instrument step |
|---|---|---|---|
| [48032358155](https://github.com/RefinedStone/akra-desktop/actions/runs/48032358155) attempt 1 | `2619ec5c` | disabled | 1,078 s |
| [48044150373](https://github.com/RefinedStone/akra-desktop/actions/runs/48044150373) attempt 1 | `f6bdc044` | miss, save refused | 1,170 s |

Most of the step is test execution, not the build. These phase times come
from the step logs:

| Phase | 48032358155 | 48044150373 |
|---|---|---|
| dependency download and compile | 53 s | 59 s |
| workspace compile | 145 s | 168 s |
| `akra-ade` library unit tests | 792 s (6,743 tests) | 835 s (6,774 tests) |
| other test binaries and the report | 88 s | 107 s |

- A dependency cache hit can remove at most the dependency phase, about 5% of
  the step. The two runs already differ by 92 s, so a single hit run cannot
  show that saving.
- After workspace cleanup, the entries were 256,936,318 bytes (registry) and
  939,943,832 bytes (dependencies). Both are below their entry caps.
- The save admission refused both entries with `shared-cache-budget`. Native
  CI caches had already filled the repository to 10,854,038,649 bytes, which
  is above the 10 GiB policy ceiling. No coverage entry was saved, so this run
  did not cause native cache eviction.
- Run 48044150373 sealed `f6bdc0446f298841ea7fb242ea91a568dc3399ea` with
  `completeness: complete`, scope `linux-host-workspace-all-features`, and the
  flags `--workspace --locked --all-features --lcov`. These are the same
  scope and flags as run 48032358155.
- Cache keys use exact matches only. The key digest includes `rustc -vV`,
  the Cargo and cargo-llvm-cov versions, the installed components, the runner
  image, the flags, and the hash of every `Cargo.toml`, `Cargo.lock`, toolchain
  file and Cargo config. A toolchain or lockfile change makes a new key, so an
  old instrumented dependency build cannot be restored.

While native CI keeps the shared cache full, no hit run is possible without a
policy change. Changing the native headroom, deleting native entries, or
buying more cache storage needs owner approval. Even with a hit, the saving is
small. The proposed next step for the coverage time is to find the slow
library unit tests under instrumentation. That work is outside #3116.

## Verification and measurement record

| Case | Evidence required |
| --- | --- |
| disabled/free unsupported/fork/draft/Dependabot/private | No OIDC, explicit skip |
| eligible PR | Sonar task/analysis, PR head and base, check decoration |
| branch baseline | prerelease and dev (when plan allows); record actual analysis order |
| stale/retarget/cancel/rerun | Current head only, no old gate treated as current |
| invalid config / OIDC / network | Independent failure, existing gate unaffected |
| quality error | Advisory ERROR, existing gate unaffected |
| Rust/TS scope | Actual indexed counts, generated exclusions, no duplicate builds |
| report/coverage | Exact SHA, rejected malformed/stale/partial; no import until proven |

For at least 10 representative PRs and three branch runs, collect run/attempt,
source SHA, event/base, change type, runner/queue/start/end, scan submission
and compute duration, status, cold/warm, current CI gate duration, GitHub
minutes and billing evidence. Compare similar change types, runner/cache
conditions, and pre/post cohorts. Small samples do not establish a reliable
p95; record exclusions and canceled/failed runs separately.

Targets (not measured): scan p95 <=10 minutes, Dev Gate p95 <=+5%, no
additional cargo test/build or npm install/build, and monthly cost zero. The
only added Rust work is the push Clippy job below (owner decision, 2026-12-02).
Review debt and false positives before setting new code policy (duplication
<=3%, ratings A, coverage >=80% only with complete valid reports).
Do not enable enforcement without explicit owner approval.

### PR advisory evidence (2026-12-11, #3090)

The GitHub branch rules API listed `Dev Gate` from GitHub Actions as the required
status for `dev`. The repository was running Sonar mode `multi`. Eleven merged
PRs covered documentation, Desktop changes and CI changes. Each scan, Dev Gate and
GitHub check named `SonarCloud` was checked against the final PR head SHA through
the commit check-runs API. The PR rollup provided the additional Sonar decoration
column. The table uses abbreviated SHAs. The linked PRs and check API identify the
full SHAs.

| PR | Head SHA | Change | Scanner | GitHub `SonarCloud` | PR `SonarCloud Code Analysis` | Dev Gate |
| --- | --- | --- | --- | --- | --- | --- |
| [#3462](https://github.com/RefinedStone/akra-desktop/pull/3462) | `d068c53a7d86` | CI | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48612434174/job/149388118895) | [Success](https://github.com/RefinedStone/akra-desktop/runs/149389362539) | [Success](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3462) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48612434187/job/149389683650) |
| [#3461](https://github.com/RefinedStone/akra-desktop/pull/3461) | `fd2345c85772` | Docs | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48612001206/job/149386561506) | [Success](https://github.com/RefinedStone/akra-desktop/runs/149387805540) | [Success](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3461) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48612001324/job/149386875623) |
| [#3457](https://github.com/RefinedStone/akra-desktop/pull/3457) | `737031f58b99` | Desktop | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48604410716/job/149359240006) | [Failure](https://github.com/RefinedStone/akra-desktop/runs/149362901395) | [Failure](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3457) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48604411203/job/149360251334) |
| [#3456](https://github.com/RefinedStone/akra-desktop/pull/3456) | `2c0233b464a6` | Desktop | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48602256717/job/149351724074) | [Success](https://github.com/RefinedStone/akra-desktop/runs/149354625229) | [Success](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3456) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48602256235/job/149353240101) |
| [#3455](https://github.com/RefinedStone/akra-desktop/pull/3455) | `d5058daf8162` | Desktop | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48599950976/job/149343057159) | [Success](https://github.com/RefinedStone/akra-desktop/runs/149346513774) | [Success](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3455) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48599950793/job/149346577786) |
| [#3454](https://github.com/RefinedStone/akra-desktop/pull/3454) | `44cb7605430d` | Desktop | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48591839890/job/149313589415) | [Success](https://github.com/RefinedStone/akra-desktop/runs/149316692878) | [Success](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3454) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48591839851/job/149318407475) |
| [#3446](https://github.com/RefinedStone/akra-desktop/pull/3446) | `225387f291fe` | CI | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48579181124/job/149267862881) | [Success](https://github.com/RefinedStone/akra-desktop/runs/149269730136) | [Failure](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3446) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48579181269/job/149269497077) |
| [#3445](https://github.com/RefinedStone/akra-desktop/pull/3445) | `5767393ad24a` | Docs | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48577563319/job/149262096334) | [Success](https://github.com/RefinedStone/akra-desktop/runs/149263640199) | [Success](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3445) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48577563425/job/149262522399) |
| [#3444](https://github.com/RefinedStone/akra-desktop/pull/3444) | `6e3e7ead1cab` | CI | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48574331899/job/149250636122) | [Success](https://github.com/RefinedStone/akra-desktop/runs/149252344372) | [Success](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3444) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48574331912/job/149252169860) |
| [#3442](https://github.com/RefinedStone/akra-desktop/pull/3442) | `e89b68911f11` | CI | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48572858938/job/149245337386) | [Success](https://github.com/RefinedStone/akra-desktop/runs/149247236833) | [Success](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3442) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48572859137/job/149245993628) |
| [#3440](https://github.com/RefinedStone/akra-desktop/pull/3440) | `5d1302d1e4e0` | CI | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48567296718/job/149225467853) | [Success](https://github.com/RefinedStone/akra-desktop/runs/149228625172) | [Success](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3440) | [Success](https://github.com/RefinedStone/akra-desktop/actions/runs/48567296361/job/149226922378) |

In #3457, the scanner submitted its report, both Sonar checks failed, and the PR
merged after its Dev Gate passed. #3446 exposes different conclusions in the two
advisory checks. Verify the PR revision and the Sonar analysis before using either
result. Record both when they disagree. Scan submission records the report transfer.

On dev commit `765625ac5e9d1bc7dae67918ab6044592f841442`, the two
`githubactions:S6506` findings for curl protocol restrictions resolved as `FIXED`.
The overall advisory gate still returned `ERROR` with new security rating 5 and
0.1% duplication. The API's public analysis history returned this commit under
analysis `395f9003-0ba2-40b4-b168-548466db99f6`.
[Scanner run](https://github.com/RefinedStone/akra-desktop/actions/runs/48612983520) ·
[Server gate](https://sonarcloud.io/api/qualitygates/project_status?analysisId=395f9003-0ba2-40b4-b168-548466db99f6)

Production stays advisory. The workflow tests exercise Free-mode eligibility and
retarget, cancellation-group and metadata edit rules. On Linux, the tests also
run the advisory summary step with synthetic Sonar responses. They verify poll
exhaustion, request timeouts at both endpoints, request and compute failures,
and omission of stale results. Live evidence covers the current `multi` mode.
A stopped run on an older #3457 head is available as a cancellation example.
A matched duration and cost study belongs to #3091.
[Cancelled revision of #3457](https://github.com/RefinedStone/akra-desktop/actions/runs/48603249009)

The #3090 trial used a 1 ms client deadline for the live Sonar task request
on commit `2ed8a0cea786cee8b5cc3b5a2967b5a669dbe827`. The scanner submitted
successfully. The summary confirmed the current source and recorded
`API_TIMEOUT` for task `AaJkYpe93MKdnNhO7r9s`. Dev Gate and both external Sonar
checks passed on that revision. The workflow uses the standard five-second
deadline. The synthetic `PENDING` case covers compute queue exhaustion.
[Live timeout receipt](https://github.com/RefinedStone/akra-desktop/actions/runs/48751980598/job/149869745899) ·
[Dev Gate](https://github.com/RefinedStone/akra-desktop/actions/runs/48751980771/job/149870137327) ·
[SonarCloud](https://github.com/RefinedStone/akra-desktop/runs/149870949061) ·
[SonarCloud Code Analysis](https://github.com/RefinedStone/akra-desktop/runs/149870945299)

[PR #3497](https://github.com/RefinedStone/akra-desktop/pull/3497) started on a
stack branch outside the Sonar trigger and kept head `e21ee683e978` when
retargeted to `dev`. The retarget started the
[Sonar scan](https://github.com/RefinedStone/akra-desktop/actions/runs/48681950815).
Both [SonarCloud](https://github.com/RefinedStone/akra-desktop/runs/149635958634)
and [SonarCloud Code Analysis](https://github.com/RefinedStone/akra-desktop/runs/149635954147)
passed on that head. The unauthenticated exact task lookup returned 404 while
the PR was still open and its [public PR gate](https://sonarcloud.io/api/qualitygates/project_status?projectKey=RefinedStone_codex-exec-loop&pullRequest=3497)
reported `OK`. The validation PR was closed without merging.

### Automatic Clippy report on push (owner decision, 2026-12-02)

Every push to `dev` (multi mode) or `prerelease` runs the `Sonar Clippy report
(push)` job in the same `Sonar Quality` run, then the scan imports its report.
The report and the scan use the same run, attempt and SHA, so a later merge
cannot make the report stale. The Clippy job runs merged code only, has
`contents: read` and no OIDC, and restores (never saves) the native `rust-lint`
cache. The scan job recomputes the expected identity from its own checkout,
run and toolchain (`sonar-report.mjs verify-same-run`). A failed, cancelled or
unverifiable Clippy report leaves the scan running without it. PR scans never
run Clippy. This job adds a full-workspace Clippy run on each `dev` push; it
does not block a merge. It runs without `-D warnings`, so Clippy warnings
appear as Sonar issues; native CI keeps `-D warnings` as the merge rule. If
only the scan job is re-run, its run attempt no longer matches the report and
the scan runs without Clippy; re-run the whole workflow instead.

For target misses, compare the lint prefix and the previous prerelease
warmer's save time before attributing the miss to eviction. The
[Clippy cache study for #3655 and #3091](../validation/sonar-clippy-cache-3655.md)
records a real fallback, misses and cancellation evidence. Keep the push
job restore-only; the coverage cache in #3116 is a different workload.

### Exact report import procedure (coverage, manual Clippy)

After the report producer and scanner changes merge, dispatch coverage on the
current protected branch using the workflow ID/path, and wait for its success.
Clippy normally comes from the automatic push job above; a manual native full
run remains a fallback. Do not launch a Clippy build for a PR scan. Prefer
`prerelease` for coverage: its HEAD moves only on promotion, so the exact-SHA
reports stay current while the producer runs. Example for an exact
branch SHA (replace IDs with successful runs of that SHA):

```sh
gh workflow run sonar-coverage.yml --ref dev -f suite=both
gh workflow run sonar-quality.yml --ref dev -f rust_coverage_run_id=<id> -f ts_coverage_run_id=<id>
```

Use `clippy_run_id` only for a matching complete manual native full run.
If the branch advanced, do not import the old reports. No automatic coverage
retrieval on PRs or pushes. Missing inputs leave coverage unmeasured; 0.0%
from the scanner's Zero Coverage Sensor is not a measured coverage result.
The scanner log and server measures must still confirm that each report was
actually imported. Do not claim success from a validated artifact alone.

### Observed baseline, 2026-12-02

- [Dev scan 46810752165](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46810752165):
  496 s job, 472 s submission step, CE 9.987 s, revision
  `435142b4114842ece281d705319ec3871136d7cd`, analysis
  `6d1464e6-7b2b-42e2-ac23-0eaf465cd403` SUCCESS. Server indexed 2,459
  files (552,915 source LOC; Rust 490,047 / TS 36,341). Existing debt:
  bugs 44, vulnerabilities 77, code smells 48, duplication 0.8%.
  These are initial Sonar findings, not verified defects or enforcement.
  Quality gate NONE; no LCOV report. Rust and JS/TS sensor present, but
  scanner logged one invalid UTF-8 Protobuf error and did not select the
  intended desktop tsconfigs. Correct property to `sonar.typescript.tsconfigPaths`
  per official SonarCloud language docs; confirm in next real scan.
- [PR 3110 scan](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46811288687):
  263 s job, 242 s submission; [matching Dev Gate](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46811288694)
  120 s wall. Sonar PR API returned exact SHA
  `99a35baf6957e8fc0cd912eb8ea4a59c2d19ca39` and GitHub app check.
  Gate ERROR (new security and absent coverage), advisory only. The four
  reported security findings prompted changes in #3110.
- Initial sampling is 1 real PR / 1 branch commit, not a performance conclusion.
  Run the read-only collector as new samples accumulate:
  `node scripts/sonar-observation.mjs 2026-12-01 /tmp/akra-sonar-observation.json`.
  It preserves run/attempt/SHA, matches dev gates, deduplicates PRs, and
  separates failed/skipped/no-submit runs. A later title/body-only PR edit
  retains the prior source observation only when both exact-attempt job logs
  prove eligible metadata-only skip and matching SHA, PR and target.
  Missing/conflicting logs, a changed target/SHA or a real newer source
  result never preserve an older successful observation. Metadata edits are
  not additional samples. Compare compatible cohorts only;
  `primaryStartDelaySeconds` includes prerequisite execution and must not be
  treated as runner queue time. `firstJobStartDelaySeconds` is only a run-level
  scheduling proxy. `primaryJobCreatedToStartedSeconds` measures a job-level
  scheduling delay when the attempt-specific job timestamps exist. Neither
  isolates true runner queue time (`queueSeconds: null`).
  Schema v1 historical `queueSeconds` means primary start delay, not queue time.
  Server compute/decoration, cache classification, billing and 10 PR/3
  distinct branch-commit requirement still need actual evidence.

### CI timing sample, 2026-12-11 (#3091)

The read-only collector captured 97 Sonar workflow runs and 49 Dev PR Checks
runs on December 11 UTC. Its snapshot completed at 10:18:32 UTC. It retained
42 PR submissions and 32 distinct `dev` push submissions. All 42 PR revisions
matched a successful Dev Gate by PR, head SHA, head branch and target. Four
verified metadata-only edits retained an earlier same-source observation.
The 74 latest scanner submissions succeeded. The collector excluded 12
PR or branch observations from the submission outcome count, including
non-submission skips, cancellations and runs still in progress.

All active scan jobs used `ubuntu-latest`. Times below are in seconds. Wall
time starts when GitHub creates the workflow run, so push wall time includes
the Clippy prerequisite. The PR wall sample omits one rerun.

| Cohort | Scan job n / p50 / p95 / range | Submission step n / p50 / p95 | Run-to-scan wall n / p50 / p95 | Summed runner time |
| --- | --- | --- | --- | --- |
| PR | 42 / 142 / 255 / 102–319 | 42 / 122 / 231 | 41 / 146 / 259 | 6,395 s |
| `dev` push | 32 / 352 / 428 / 264–430 | 32 / 327 / 395 | 32 / 539 / 661 | 17,231 s |

The scan job p95 met the 600 s target in both cohorts. The push workflow p95
reached 661 s through scan completion. The GitHub job-creation-to-start p95
was 3 s for the scanner in both cohorts. This measures job scheduling delay.
True runner queue time and Analysis Engine compute duration remain unmeasured
for this sample.

| Sample | Source SHA | Clippy / scan / wall | Report archive | Server gate |
| --- | --- | --- | --- | --- |
| [`dev` push](https://github.com/RefinedStone/akra-desktop/actions/runs/48758062861) | `4969dcbc86a2` | 157 / 295 / 459 | 1,261 B | ERROR |
| [`dev` push](https://github.com/RefinedStone/akra-desktop/actions/runs/48754452589) | `0c9f706de` | 216 / 272 / 495 | 1,261 B | ERROR |
| [`dev` push](https://github.com/RefinedStone/akra-desktop/actions/runs/48752995581) | `a811484e1` | 220 / 287 / 513 | 1,261 B | ERROR |
| [`prerelease` push](https://github.com/RefinedStone/akra-desktop/actions/runs/48204616953) | `bd998c869d02` | 181 / 389 / 588 | 918 B | Submission confirmed |

The PR sample includes [#3557](https://github.com/RefinedStone/akra-desktop/actions/runs/48741900494)
with a Rust lane, [#3517](https://github.com/RefinedStone/akra-desktop/actions/runs/48719815751)
with a Node lane, and [#3562](https://github.com/RefinedStone/akra-desktop/actions/runs/48754130886)
with only the documentation gate. The workflow runs no Clippy report job or
Node build for a PR. The separate push Clippy job adds measurable runner
time. The 23,626 summed runner seconds describe job occupancy. Actual
GitHub charges and Sonar plan charges were unavailable to the collector.

The pre-activation slice from December 1 00:00 UTC through December 2
04:33:42 UTC contains two successful Rust-plus-Node Dev Gates
([124 s](https://github.com/RefinedStone/akra-desktop/actions/runs/46807348790)
and [141 s](https://github.com/RefinedStone/akra-desktop/actions/runs/46807746731))
and one [49 s documentation gate](https://github.com/RefinedStone/akra-desktop/actions/runs/46801265615).
After activation, the December 11 slice included 18 Rust-plus-Node gates
(p50 142 s, 119–390 s) and nine documentation gates (p50 50 s, 46–54 s).
Cache conditions and revisions differ. These cohorts leave the +5% Dev Gate
budget unverified. #3091 also retains provider billing evidence and the
remaining live matrix cases.

Billing account and OSS license eligibility are not proven by successful
analysis; the owner explicitly activated multi on the public project. No
billing, required status check or license change was made.

### Repository rename (2026-12-02)

GitHub repository ID `1201646585` now resolves to `RefinedStone/akra-desktop`.
Sonar workflow eligibility, report provenance and observation API calls use that exact canonical repository name.
The existing Sonar project key remains unchanged; do not infer a new key from the GitHub name or change the plan/binding automatically.
Reports sealed under the old repository name are historical evidence, not reusable for a different current SHA.
