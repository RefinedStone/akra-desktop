# SonarQube Cloud onboarding (advisory, #3085/#3086/#3087)

## Account and authorization

The owner reported the EU organization `refinedstone`, public project
`RefinedStone_codex-exec-loop`, GitHub App restricted to this repository,
automatic analysis OFF, organization GitHub OIDC ON, Sonar main branch
`prerelease` and long-lived pattern including `dev` on 2026-12-02 in #3086.
The public branch API confirmed prerelease is the Sonar main branch.
These are reported configuration facts, not evidence of a successful scan.

The organization was created on OSS, but Sonar's [official plan description](https://docs.sonarsource.com/sonarqube-cloud/administering-sonarcloud/managing-subscription/subscription-plans)
describes that plan as for open-source organizations. Akra ADE's source-available
license retains restrictions. Get written eligibility confirmation for the actual
license or switch to the public Free plan before sending source. Do not claim OSS
qualification from visibility or the sign-up UI alone. No trial, paid plan,
license or default-branch change is required or authorized here.

## Repository variables

GitHub > Settings > Secrets and variables > Actions > Variables:

| Variable | Value |
| --- | --- |
| AKRA_SONAR_MODE | `disabled` (default when unset); `free` or `multi` only after owner checks below |
| SONAR_PROJECT_KEY | `RefinedStone_codex-exec-loop` |
| SONAR_ORGANIZATION | `refinedstone` |
| SONAR_REGION | `eu` (default) |

Before enabling: verify billing at zero, confirm public project visibility and
repository binding, review dashboard disclosure, confirm Free/OSS eligibility
and select the corresponding mode. Keep Automatic analysis OFF. No SONAR_TOKEN
secret; the pinned auth action exchanges GitHub OIDC for a short-lived project token.
Only the scan job has id-token: write. If changing region or binding, review
the workflow first. On private transition disable before changing visibility.

## Activation / first scan

Follow dev → main-confirm → promotion; never push changes to main/prerelease.
The workflow dispatch UI is available after the workflow reaches the default
branch. First run prerelease on the approved plan to establish the Sonar main
baseline. Then if authorized multi, run dev and a trusted PR targeting dev;
check the actual PR head SHA/target and GitHub decoration. Review the
scan log for indexed Rust and TS counts, TS config parsing, generated exclusions,
and absence of cargo clippy/test/build and npm install/build. Missing coverage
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
made. Billing console and written OSS eligibility remain unverified.
