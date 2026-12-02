# Sonar advisory operations (#3090/#3091)

This independent workflow is not required for merge. A scan submission is not
a successful server Quality Gate. The step summary records source SHA,
target, mode, scan outcome and (where returned by public APIs) the
compute task/analysis ID and quality status. PENDING/UNKNOWN are not passes.
Use the project dashboard to check the final result. The scan job has a
20-minute timeout; public compute polling is bounded and advisory.

## Recovery

- Missing mode or unsupported event: explicit skip with no auth. See
  [onboarding](sonar-onboarding.md). A fork, draft, Dependabot, or non-public
  repository must never be sent to the scanner.
- OIDC 403/404: check binding, organization OIDC setting, plan and project key.
  Never paste tokens into comments, logs, artifacts or workflow files.
- Wrong SHA/retarget/stale run: verify current PR head and base. The workflow
  cancels earlier runs per PR/ref and checks the live head before authentication.
  Do not use the dev synthetic merge SHA as the analyzed PR SHA.
- Scanner errors: inspect separate Sonar job logs, shallow clone, analyzer
  compatibility and indexed file counts; never mark Dev Gate failed based on Sonar.
- Emergency stop: set AKRA_SONAR_MODE=disabled, cancel active Sonar runs,
  disable workflow if needed, revoke project binding/OIDC with owner approval.
  On private transition/plan change, stop before changing visibility.
- No paid plan, license, required check, branch protection or promotion policy
  changes. No stored token. Sonar failure must not block existing functional CI.
- If a required check is proposed later, require separately approved PR,
  exact check/App identity, skip/error policy and rollback drill. Keep current
  Dev Gate, after-merge evidence, Confirm Main and Promote Prerelease unchanged.

## Report integration decision

The native Rust lint job currently uses a synthetic merge checkout for PRs;
the Sonar workflow uses the PR head. Existing Clippy stays mandatory where
already required, but a synthetic-merge report cannot be attributed to a
different PR head, even if tree is similar. No new compilation in scan.
Manual full validation on public `dev`/`prerelease` may publish a supplemental Clippy report without a second lint call. Ordinary PR lint stays unchanged; the synthetic merge report is never imported as a PR-head result. The producer emits only normalized tracked Rust primary diagnostics, with raw Cargo JSON kept in a temporary file and deleted. It seals successful results with run/attempt/SHA/tree, toolchain, flags, package scope and SHA-256; failed, cancelled or malformed results are not published. The independent scanner does not yet consume artifacts: verify a real exact-branch producer and the Sonar importer first. Coverage is separate (#3089).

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

## Verification and measurement record

| Case | Evidence required |
| --- | --- |
| disabled/free unsupported/fork/draft/Dependabot/private | No OIDC, explicit skip |
| eligible PR | Sonar task/analysis, PR head and base, check decoration |
| branch baseline | prerelease first, then dev if allowed |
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

Targets (not measured): scan p95 <=10 minutes, Dev Gate p95 <=+5%, zero
additional cargo clippy/test/build or npm install/build, and monthly cost zero.
Review debt and false positives before setting new code policy (duplication
<=3%, ratings A, coverage >=80% only with complete valid reports).
Do not enable enforcement without explicit owner approval.

As of initial implementation, no live scan, decoration, billing evidence or
10-PR/3-branch comparison has been established. These remain open acceptance
conditions, not completed by the fixture tests.
