# Native Packaging and Release

상태: **완료**. 현재 배포 계약이다.

[한국어](../ko/reference/release.md)

This is the current operator, bundle, and publication contract for the Rust client.

## Build a Bundle

```bash
./scripts/package_native_release.sh
./scripts/package_native_release.sh --target aarch64-apple-darwin
./scripts/package_native_release.sh --profile debug
```

The default profile is `release`. Prefer native Windows packaging over unvalidated cross-linking.
`SOURCE_DATE_EPOCH` fixes timestamps; otherwise packaging uses the checked-out `HEAD` timestamp.
Every target uses the existing `.tar.gz` release format.

```text
dist/native/
  akra-ade-<version>-<target>/
  akra-ade-<version>-<target>.tar.gz
  akra-ade-<version>-<target>.tar.gz.sha256
```

The bundle contains the native binary, launcher, runtime app-server skills, `scripts/gh-akra.sh`,
`README.md`, this document as `OPERATOR.md`, font notice, `VERSION.txt`, guarded example prompts,
and `SHA256SUMS.txt`. Example prompts are never executed automatically.

The npm distribution uses `@refinedstone/akra` plus platform-specific optional dependencies. The
JavaScript launcher only selects and executes the Rust binary.

### Distribution channels

| Channel | Target and entry point | Candidate files |
| --- | --- | --- |
| Native GitHub archive | Linux x64, Windows x64, macOS Apple Silicon. Run `akra` or `akra.cmd`. | `akra-ade-<version>-<target>.tar.gz` and its `.sha256`. The bundle contains `LICENSE` and `THIRD_PARTY_NOTICES`. |
| npm | Install `@refinedstone/akra`. Run `akra`. | The optional dependencies resolve `@refinedstone/akra@<version>-linux-x64`, `-win32-x64`, and `-darwin-arm64`. The main tarball and each platform tarball carry the project license and third-party notices. |
| Desktop | [R8 installer](17-akra-desktop/roadmap/R8-packaging-and-operations.md). Open `Akra ADE`. | Windows NSIS or macOS DMG with Gateway, Tunnel, and notices. The app ID is `kr.akra.ade`. The profile path follows the [naming contract](../reference/naming.md). |

[v1.3.5](https://github.com/RefinedStone/akra-desktop/releases/tag/v1.3.5) uses the historical `codex-exec-loop-native` archive names.
The Windows x64 Desktop development installer started its bundled Gateway and installed Tunnel on a disposable profile.
The Apple Silicon Tunnel runtime was built and verified separately. The macOS Desktop installer, a release-profile candidate,
and the new candidate's native and npm upgrades still need acceptance. See [#3354](https://github.com/RefinedStone/akra-desktop/pull/3354)
and [#2589](https://github.com/RefinedStone/akra-desktop/issues/2589).

## Verify Integrity

```bash
./scripts/verify_native_release.sh \
  --archive dist/native/akra-ade-<version>-<target>.tar.gz \
  --bundle-dir dist/native/akra-ade-<version>-<target> \
  --version <version> \
  --target <target> \
  --profile release
```

Verification requires Node.js 18+; archive-policy verification also requires `tar`. The bundle
manifest hashes unpacked files, and the adjacent `.sha256` hashes the archive. Sorted `ustar`
members, normalized metadata, a fixed epoch, and a timestamp-free gzip header make identical
source/binary inputs reproducible.

## Operator Prerequisites and Launch

- official Codex CLI on a trusted `PATH`, with `codex login` complete
- target workspace access and normal Codex session/history access
- Linux sandbox readiness: official adjacent `codex-resources/bwrap` or compatible system `bwrap`
- a private `$CODEX_HOME` on Unix; Akra does not repair upstream auth/rollout file modes

Rust is not required after the bundle is built.

```bash
cd /path/to/workspace
akra
```

On Windows PowerShell, change to the workspace and run `akra`; the bundle launcher is `akra.cmd`.
The native binary may also be run directly. In candidates after fullscreen retirement, no arguments
prints help and exits 0 without starting a Gateway. Use Desktop for interactive work, and
`akra gateway --help` for Gateway lifecycle commands. An older published release can behave differently.

Useful configuration:

- `AKRA_GITHUB_PR=owner/repo#123`
- `AKRA_GITHUB_POLL_INTERVAL_SECS=60`
- `AKRA_GITHUB_LOGIN=<login>` or repo-local `akra.githubLogin`
- `AKRA_GITHUB_TOKEN=<token>` only when a trusted `gh auth token` is unavailable

Before GitHub writes, run `bash scripts/gh-akra.sh auth write-status`. The removed legacy credential
scan is unsupported; the GitHub API helper does not read repository credential helpers or credential
files directly.

## Smoke Check

These are acceptance steps for a release candidate, not a report of a completed installation.
Use a disposable Git workspace and fresh, separate `AKRA_HOME` and `CODEX_HOME`. Remove any inherited
`AKRA_GATEWAY_ENDPOINT` and use no live credentials or provider account. Do not run against an existing
profile. If verifying the bundled daemon, do not override `AKRA_GATEWAY_BIN` or use a companion daemon.

1. Where applicable on Linux, verify the Codex sandbox with
   `codex sandbox -C "$PWD" -P :read-only /usr/bin/true` from the disposable workspace.
2. Run the candidate's `akra` and `akra --help` with no input. Check that both print help and
   exit 0 without creating configuration or starting a daemon, and that terminal mode is unchanged.
   `akra describe --json` prints the kernel contract; `akra gateway --help` lists lifecycle commands.
3. With an isolated local provider fixture, run `akra gateway start --json` and check the endpoint
   belongs to the test profile. Run it again and check `reused: true`. `akra-gateway`, when included
   as a separate executable, instead runs the foreground daemon with no arguments.
4. Inspect only the test workspace with `akra doctor <workspace> --human`,
   `akra queue <workspace> --json`, and
   `akra kernel query planning --workspace <workspace> --json`. Replace the placeholder with the
   absolute test path. An empty workspace need not have planning records. Do not initialize, submit a
   model turn, resume a real conversation, or publish anything for this check.
5. Run `akra gateway stop --json` with the same isolated profile. Check the daemon stopped; if it reports
   `gateway_busy`, report the live dependency rather than forcing it.

Record the candidate SHA, OS, launcher/binary used, and each observed result. Source and fixture checks do
not certify an installed upgrade. See [terminal CLI verification](https://github.com/RefinedStone/akra-desktop/blob/dev/docs/validation/tui-r6-removal.md).

## Publication Contract

The tag workflow is `.github/workflows/release-native-assets.yml`.

- Only stable `vMAJOR.MINOR.PATCH` tags are accepted.
- The resolved tag commit must equal `GITHUB_SHA`, be contained in fetched `origin/prerelease`, and
  match the version in `Cargo.toml`.
- Published targets are Linux x64, Windows x64, and macOS Apple Silicon.
- Every upload includes the archive and its checksum; jobs verify exact assets, bounded safe
  extraction, regular member types, and archive identity before mutation.
- Each target can upload a CycloneDX 1.6 report in the Actions artifact
  `native-build-sbom-<target>-attempt-<attempt>`. The report binds the verified archive and packaged
  executable digests to the release commit, Cargo.lock, and target libraries observed during the
  existing release build. The report marks coverage incomplete because linker elimination, bundled
  C code, and OS libraries need separate evidence.
- Set the repository variable `AKRA_NATIVE_SBOM_ATTESTATION` to `true` to enable advisory signatures
  for those reports on verified release tags. The signer uses the SHA-256 that the report generator
  verified. Run `scripts/verify_native_attestation.sh --sbom --tag <tag> --commit <sha> <archive>`
  against the downloaded release archive to check the signed CycloneDX report.
- The `v*` push trigger is broader than the stable version validator. It does not protect the tag
  ref. The `publish-npm` job runs on GitHub-hosted Ubuntu in `npm-release`. It uses
  [npm trusted publishing](https://docs.npmjs.com/trusted-publishers/) with GitHub OIDC.
  Check both the deployment policy and the npm configuration before tagging.
- Platform packages publish before the main package. Immutable versions first use the
  `release-staging` dist-tag; the workflow then converges `latest` and `platform` forward without
  allowing an older concurrent run to move them backward.
- Publication uses one verified `npm pack --json` tarball per package, `--provenance`, pinned npm
  registry routing, and no lifecycle scripts. The workflow pins npm 11.21.3 for OIDC support
  in both `publish` and [`dist-tag`](https://docs.npmjs.com/adding-dist-tags-to-packages/).
  The preflight checks the identity exchange without saving credentials. Each npm write
  requests fresh authorization. A successful exchange alone does not prove either write permission.
- Rerunning the same tag verifies already-published versions and same-named release assets
  byte-for-byte before completing missing mutations.
- GitHub Release creation waits until all npm packages succeed. A failure after partial npm
  publication leaves no public GitHub Release; rerun the unchanged tag after fixing the external
  cause.
- Release publication is not byte-atomic across npm and GitHub. The workflow is instead
  identity-pinned, immutable, retryable, and convergent.

Package from a clean checkout with the pinned Rust toolchain, preserve the exact source SHA and
archive checksum, and download published assets once for final verification.

### Release Protection Status

**Observed on 2026-11-29 ([#2870](https://github.com/RefinedStone/codex-exec-loop/issues/2870)):**
The authenticated inventory for `RefinedStone/codex-exec-loop` returned one active branch ruleset
(`Protect prerelease delivery`, matching `refs/heads/prerelease`) and no tag ruleset. The
environment inventory returned `total_count: 0`. Direct `npm-release`, deployment policy, and
environment secret-name reads returned HTTP 404; the legacy tag protection endpoint also returned
404. A 404 alone does not distinguish absence from restricted visibility or an unavailable
endpoint. The repository Actions secret inventory contained the name `NPM_TOKEN`. No value, npm
permissions, or package scope was inspected. Treat release protections as **not verified**.

**Applied on 2026-12-03:** the owner created `npm-release` with a `v*` **Tag** deployment policy
(no branch entries), required approval by RefinedStone, and administrator bypass disabled.
Self-review stays allowed because the repository has one maintainer; with self-review prevented,
nobody could approve a release.

**Read back on 2026-12-10:** `RefinedStone/akra-desktop` has two active tag rulesets for `refs/tags/v*`.
Rule `29144732` limits tag creation to the approved release actor. Rule `29144714` restricts updates
and deletions without a bypass. The environment permits `v*` tags, requires the single maintainer's
approval, permits self-review, and disables administrator bypass. The environment has no Actions secrets.
The repository secret inventory contains `NPM_TOKEN`. Registry-side package scope still needs verification
before publishing. See [#2870](https://github.com/RefinedStone/akra-desktop/issues/2870) and the
[read-only inspection procedure](../reference/release-tag-rulesets.md).

### Review policy when a second maintainer is available

- Once a second eligible maintainer is available, require independent approval on `npm-release`
  and enable prevent self-review. Until that policy is approved, retain the December 3
  single-maintainer exception above. Keep administrator bypass disabled. Use a **Tag**
  policy of `v*` and no branch policy entries. The environment pattern selects refs; the
  workflow still rejects everything except a stable `vMAJOR.MINOR.PATCH`.

### Read-Only Preflight

Run with an authenticated operator account that can inspect the policies. Substitute the current
canonical repository name if it changes. Record statuses, names and policy flags only.

```bash
repo=RefinedStone/akra-desktop
api="repos/$repo"
gh api user --jq '.login'
gh api "$api" --jq '{full_name, admin: .permissions.admin}'
gh api --paginate "$api/rulesets?includes_parents=true&per_page=100" \
  --jq '.[] | {id, name, target, source_type, enforcement}'
gh api "$api/rulesets/<id>" \
  --jq '{name, target, enforcement, refs: .conditions.ref_name, rules: [.rules[].type],
    bypass_visible: has("bypass_actors"), bypass_modes: [.bypass_actors[]?.bypass_mode]}'
gh api --paginate "$api/environments?per_page=100" \
  --jq '{total_count, names: [.environments[].name]}'
gh api "$api/environments/npm-release" \
  --jq '{name, can_admins_bypass, deployment_branch_policy,
    protections: [.protection_rules[] | {type, prevent_self_review, reviewer_count: (.reviewers | length)}]}'
gh api --paginate "$api/environments/npm-release/deployment-branch-policies?per_page=100" \
  --jq '.branch_policies[] | {name, type}'
gh api --paginate "$api/actions/secrets?per_page=100" \
  --jq '.secrets[] | select(.name == "NPM_TOKEN") | .name'
gh api --paginate "$api/environments/npm-release/secrets?per_page=100" \
  --jq '.secrets[] | select(.name == "NPM_TOKEN") | .name'
```

Before rollout or tag creation, the repository owner must confirm:

1. The active repository and inherited rulesets cover the intended tag with no unintended
   exclusions. Confirm the actual creation actor and bypass scope in Settings, and confirm it
   cannot bypass update/deletion restrictions. An omitted bypass field is not an empty list.
2. The eligible User reviewer and coverage match the approved single-maintainer exception:
   self-review allowed, administrator bypass disabled, and only the intended tags permitted.
   Do not substitute the proposed two-person policy for the current approval. Confirm flags not exposed by
   the API in Settings; stop if required evidence remains unavailable.
3. In [npm package settings](https://www.npmjs.com/package/@refinedstone/akra/access), verify
   the GitHub Actions publisher for `@refinedstone/akra`. All three platform versions and the
   launcher share this package. Match owner `RefinedStone`, repository `akra-desktop`, workflow
   filename `release-native-assets.yml` and environment `npm-release`. Enable **Allow npm publish**
   and **Allow npm dist-tag**. Staging alone cannot publish the release or update its tags.
   A new configuration needs its first successful publication within two days.
   The workflow does not read the legacy `NPM_TOKEN`. The inventory above records historical
   exposure only. Do not publish a test version or disclose credentials during preflight.
4. The frozen candidate SHA is contained in freshly fetched `origin/prerelease`. In the candidate
   checkout, fetch `git fetch --no-tags origin prerelease` and require
   `git merge-base --is-ancestor "$sha" refs/remotes/origin/prerelease` to succeed. Check the
   stable tag name against the candidate's `Cargo.toml` with
   `bash scripts/validate_native_release_version.sh --tag "$tag"` from that checkout. Use
   `git ls-remote --exit-code --refs origin "refs/tags/$tag"` to check whether the exact remote
   ref exists (exit 2 means no match; other errors do not establish availability).
5. The evidence still matches the canonical repository after any rename. A docs review or a
   successful preflight is not approval to create a tag or publish.

### Non-Destructive Rollback Verification

Before an authorized policy change, save the preflight evidence and expected ref and publication
state. If the rollout needs to be reverted, stop the release. After the authorized owner restores
the agreed prior settings, rerun the same GET checks and compare enforcement, ref conditions,
bypass scope, environment flags, and tag policies with the baseline. For an existing release tag,
compare its remote ref and verify its peeled commit against the frozen SHA using
`bash .github/scripts/verify-tag-target.sh --repo "$repo" --tag "$tag" --expected-commit "$sha"`.
For a previously unused tag, recheck that it remains unused. Compare GitHub Release metadata and
npm versions/dist-tags for the affected packages with the baseline using read-only queries.
Do not push a test tag, move or delete a tag, approve a deployment, rerun a release, or mutate npm
to prove rollback. If evidence differs or protection is unverified, keep the release stopped.
