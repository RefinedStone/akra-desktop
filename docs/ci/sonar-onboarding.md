# SonarQube Cloud onboarding (advisory, #3085/#3086/#3087)

## Account and authorization

The owner reported the EU organization `refinedstone`, public project
`RefinedStone_codex-exec-loop`, GitHub App restricted to this repository,
automatic analysis OFF, organization GitHub OIDC ON, Sonar main branch
`prerelease` and long-lived pattern including `dev` on 2026-12-02 in #3086.
The public branch API confirmed prerelease is the Sonar main branch.
These are reported configuration facts, not evidence of a successful scan.

The owner chose the OSS plan for this public repository on 2026-12-02. The plan
allows long-lived `dev` analysis and custom quality gates. If Sonar moves the
organization to the Free plan, set the mode to `free`: only `prerelease` and PRs
to `prerelease` stay supported. No trial, paid plan or default-branch change is
required or authorized here.

## Repository variables

GitHub > Settings > Secrets and variables > Actions > Variables:

| Variable | Value |
| --- | --- |
| AKRA_SONAR_MODE | `disabled` (default when unset); `free` or `multi` only after owner checks below |
| SONAR_PROJECT_KEY | `RefinedStone_codex-exec-loop` |
| SONAR_ORGANIZATION | `refinedstone` |
| SONAR_REGION | `eu` (default) |

Before enabling: verify billing at zero, confirm public project visibility and
repository binding, review dashboard disclosure, and select the mode for the plan (`multi` on OSS,
`free` on Free). Keep Automatic analysis OFF. No SONAR_TOKEN
secret; the pinned auth action exchanges GitHub OIDC for a short-lived project token.
Only the scan job has id-token: write. If changing region or binding, review
the workflow first. On private transition disable before changing visibility.

## Activation / first scan

Follow dev → main-confirm → promotion; never push changes to main/prerelease.
The workflow dispatch UI is available after the workflow reaches the default
branch. The first analysis ran on dev; the Sonar main (`prerelease`) baseline
comes from the first push after the next promotion. For a trusted PR, check the actual PR head SHA/target and GitHub decoration. Review the
scan log for indexed Rust and TS counts, TS config parsing, generated exclusions,
and absence of cargo test/build and npm install/build in the scan job (push
runs add a separate Clippy job; see the runbook). Missing coverage
is not a pass. No Sonar check is required for merge.

To disable, set mode disabled first. Cancel any active Sonar-only runs, then
disable the workflow or revoke organization OIDC/project App access as appropriate.
Do not change existing Dev Gate, native CI, main publication, or release settings.

## Activation evidence (2026-12-02)

Owner explicitly requested activation of `multi` on the public repository. The
GitHub variable was set and re-read. OIDC and branch analysis succeeded in
[run 46810752165](https://github.com/RefinedStone/codex-exec-loop/actions/runs/46810752165),
with the exact SHA confirmed by Sonar public APIs. Sonar PR #3110 was also
decorated. The first actual run was dev; prerelease baseline still requires
the normal promotion. No license, subscription or required-check change was
made. The billing console remains unverified.

## Quality gate (2026-12-02)

The project uses the organization gate `Akra advisory (no coverage)`. It keeps
the Sonar way new-code conditions (reliability, security and maintainability
rating A, duplication at most 3%, all security hotspots reviewed) and leaves out
new-code coverage, because no coverage report is imported yet (#3089). Add the
coverage condition back after exact-SHA coverage imports run. The gate is
advisory and is not a required check.
