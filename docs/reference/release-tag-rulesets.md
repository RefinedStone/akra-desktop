# Release tag rulesets

Related: [#2870](https://github.com/RefinedStone/akra-desktop/issues/2870).
This is a reviewable administration tool and rollout procedure. Shipping this code does not apply
GitHub settings or complete the issue's live protection acceptance.

## Exact policy

The manifest is [release-tag-rules.json](../../scripts/release-tag-rules.json). It pins
GitHub.com repository **RefinedStone/akra-desktop**, numeric ID **1201646585**, default branch
`prerelease`, and administrator **RefinedStone**, user ID **113455892**.

| Order | Ruleset | Target | Rules | Bypass |
| --- | --- | --- | --- | --- |
| 1 | Release tag immutability | `refs/tags/v*`, no exclusions | `update`, `deletion` | Explicitly empty |
| 2 | Release tag creation | `refs/tags/v*`, no exclusions | `creation` | User `113455892`, `always` |

Both desired rulesets use `enforcement: active` and target tags. The creation exception does not bypass the separate
update/deletion ruleset. No branch, role, GitHub App, or deploy-key bypass is introduced.
Administrators who can edit repository settings can still change the rulesets themselves; these
rules do not remove that administrative authority.

The native release workflow starts from an existing `v*` tag. Its stable-version validator remains
stricter than that pattern. The asset publisher uses `gh release create --verify-tag`, and the
`publish-npm` job uses `environment: npm-release`. No automated tag creator needs a new bypass.
See [plan 13](../plan/13-native-packaging-and-operator-runbook.md) and
[the workflow](../../.github/workflows/release-native-assets.yml).

## Read-only plan and preflight

From a trusted checkout, use the repository-local RefinedStone identity:

```bash
git config --local --get akra.githubLogin
node scripts/configure-release-tags.mjs
```

The default command performs **GET requests only**. It prints the complete desired payloads, any
recognized existing payloads and IDs, create/update/unchanged decisions, and manifest/preflight
SHA-256 fingerprints. It never creates a tag, dispatches a workflow, publishes a release, or reads
secret values. There is no `--dry-run`, repository override, force, delete, or rollback option.

The operator must trust the machine, Git/GitHub CLI installations, and the PATH supplied to this
administration process. At startup, the tool selects canonical absolute paths for both native
executables once. Empty/relative PATH entries and executables inside the current directory or
repository (including resolved aliases) are ineligible; Windows candidates require a complete
drive or UNC path and the fixed `.exe` name. Native file-header checks reject script wrappers.
Every Git/GitHub CLI call uses those selected paths without a shell. The child environment is a
snapshot with all case variants of `GIT_*` removed, and identity comes from
`git -C <repository> config --local --get akra.githubLogin`.

These checks do not verify operating-system ownership/ACLs or pin an immutable executable handle.
A same-user installation replacement can still change the file between selection and execution.
Use an operator-controlled installation and avoid concurrent CLI installation changes; absolute
selection alone does not establish trust in an arbitrary PATH directory.

Before any possible write, it checks all of the following:

- Canonical repository name and numeric ID, active repository, default branch, authenticated
  administrator ID/login, repository admin permission, and local delivery login.
- The existing `npm-release` environment ID, administrator bypass disabled, exactly the approved
  User reviewer, the explicit self-review setting, and one `v*` **Tag** deployment policy.
- All pages of repository/inherited ruleset inventory, duplicate IDs/names, and full details of
  **both** managed rulesets. Their source must be this repository and their target must be tags.
- Visible rule and bypass arrays. A missing/null `bypass_actors` field is unavailable evidence,
  not an empty bypass list.
- Exact ref conditions and supported rules/parameters/actors. Unknown policy semantics,
  additional tag rulesets, different sources/targets, or broadened bypass actors stop the plan;
  the tool does not discard them and overwrite them. Unrelated branch rulesets are left alone.

An already recognized policy can be activated or have its missing reviewed rules/creation actor
added. Different ref coverage or unrecognized policy requires separate review. Do not weaken these
checks to make an existing name match.

## Apply only after owner review

Repository setting changes require the owner's approval of the concrete two-payload plan. During
rollout, avoid concurrent ruleset administration and release-tag creation. After that approval,
the operator can explicitly run:

```bash
node scripts/configure-release-tags.mjs --apply
```

Only two write forms are supported: POST to the repository rulesets endpoint, or PUT to a managed
tag ruleset ID verified in preflight. No environment, secret, workflow permission, other repository
setting, or branch policy is changed.

The tool rechecks the complete preflight before each write, applies immutability first, and checks
the response plus a complete GET readback before continuing to creation. It checks the environment
again during these reads. Existing exact policies need no write. The two writes are **not atomic**;
read/recheck/PUT/readback is drift detection, not compare-and-swap. GitHub does not document an
atomic conditional write for these endpoints.

On failure, the JSON receipt has `applied: false`, `blocked` or `partial`, an attempted-write count,
and per-operation `confirmed`, `rejected`, `outcome_unknown`, or `not_attempted` status. A successful
write response without matching readback remains `outcome_unknown`. A transport failure may have
committed a write. Stop, save the receipt, and inspect both live rulesets before a fresh plan.
There is no automatic POST retry, rollback, or actor substitution. In particular, HTTP 422 never
falls back from `User` to a broad repository role, integration, or deploy key. A failed second write
can leave the immutability ruleset active; report that partial state rather than undoing protection.

The API version is pinned to `2026-03-10`. The official
[ruleset API](https://docs.github.com/en/rest/repos/rules?apiVersion=2026-03-10) documents the `User`
bypass actor and the visibility limitation on bypass details.
[REST conditional-request guidance](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api#use-conditional-requests)
describes the limitation on unsafe conditional writes.

## Existing environment exception and credential boundary

The approved single-maintainer policy is separate from its current readback. The
[December 3 owner-applied record](https://github.com/RefinedStone/akra-desktop/blob/bc904c926d1bd1a05b4ece8ad25f9167310a3f04/docs/plan/13-native-packaging-and-operator-runbook.md#release-protection-status)
records required approval by RefinedStone, a `v*` tag policy, no administrator bypass, and permitted
self-review because there is only one maintainer. The proposed future two-person review policy
does not replace that approved exception.

Read-only observations on **2026-12-07**:

| Readback | Observed metadata |
| --- | --- |
| Repository | `RefinedStone/akra-desktop`, ID `1201646585`, default `prerelease` |
| Tag rulesets before rollout | None; this PR does not apply them |
| `npm-release` | ID `29401290547`, reviewer User `113455892`, `prevent_self_review: false`, `can_admins_bypass: false` |
| Deployment policy | One `v*` tag entry; no branch entries |
| Environment secret inventory | Zero entries |
| Repository Actions secret inventory | The name `NPM_TOKEN` exists |

The last two observations were metadata-only GETs at **13:12:46 KST (04:12:46 UTC)**. No secret
value or npm permission was read. The current publish job uses GitHub OIDC in `npm-release`
and has no `NPM_TOKEN` fallback. See the [trusted publisher preflight](../plan/13-native-packaging-and-operator-runbook.md#read-only-preflight).
An existing
repository Actions secret is also available to other eligible workflows under GitHub's secret
access rules; the environment does not gate every use of that repository credential. GitHub secret
metadata does not reveal npm package permissions or organization-level secret eligibility.
Do not infer least privilege from the name. This tool does not move, delete, or replace the secret.

Recheck the location without retrieving values:

```bash
gh api --hostname github.com repos/RefinedStone/akra-desktop/environments/npm-release/secrets --jq '{total_count, names: [.secrets[].name]}'
gh api --hostname github.com repos/RefinedStone/akra-desktop/actions/secrets --jq '{total_count, names: [.secrets[].name]}'
```

Before closing #2870, owner-authorized live application/readback, intended release actor behavior,
approval-before-publish protection, and the npm publisher's package and action scope still
need confirmation. Any environment-secret migration is a separate approved change. The tool's
fixture success or default GET plan does not certify those live outcomes.

## Local validation

```bash
node --test scripts/configure-release-tags.test.mjs
node scripts/configure-release-tags.mjs
git diff --check
```

Fixture tests cover complete preflight before writes, repository and environment mismatch,
inherited/duplicate/wrong-target rulesets, unreadable bypass details, unrecognized semantics,
intervening edits, exact POST/PUT ordering, idempotency, partial response/readback failures, and
HTTP rejection without retry or actor widening. Fixture apply requests never reach GitHub.
