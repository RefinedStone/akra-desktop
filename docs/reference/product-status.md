# Product Status and Release Boundaries

[한국어](../ko/reference/product-status.md)

Audit baseline: [`prerelease@bd998c869`](https://github.com/RefinedStone/akra-desktop/commit/bd998c869d0200224469e01901acf870408b0b66),
2026-12-10 (Asia/Seoul). The table links implemented paths and remaining checks.
[Current Product](current-product.md) describes behavior. Test links identify coverage.

## What a User Can Do

Akra ADE brings Codex conversations, code review, task acceptance criteria, execution evidence,
and delivery results into one development workspace. Desktop is available from the `prerelease`
source tree. TUI and CLI also have published native/npm releases; the published versions do not
automatically contain the features on this branch.

| Component | Responsibility | Available entry |
| --- | --- | --- |
| Desktop | Conversation and work panels; displays state and requests actions | `npm --prefix desktop run dev` in a prepared source checkout |
| Gateway | Local client connections, app-server relay, repository Kernel host | Built/prepared by Desktop `predev`; `akra-gateway` also runs independently |
| Kernel | Repository commands, decisions, state, and evidence policy | [Kernel specification](../../schema/akra-kernel-spec.json); `akra describe --json` |
| TUI | Terminal conversations and operation views | `akra` |
| CLI | Scriptable commands and queries | `akra config`, `akra kernel`; see [Current Product](current-product.md) |

## Implementation, UI, and Evidence

All Desktop rows below are source-development features. None is a packaged Desktop release.

| Area and plan | Code / contract | UI connection | Evidence and remaining verification | Distribution |
| --- | --- | --- | --- | --- |
| Conversation and Gateway ([plan 17](../plan/17-akra-desktop/README.md)) | [Gateway](../../src/adapter/inbound/gateway/) and [session](../../desktop/src/renderer/session/desktopSession.ts) | [Composer](../../desktop/src/renderer/conversation/Composer.tsx), approvals and server requests | [Fake Gateway screen flow](../../desktop/test/e2e/server-requests.mjs); real OS/manual differences remain in [#2846](https://github.com/RefinedStone/codex-exec-loop/issues/2846) | Source |
| Next turn queue, model, reasoning, and engine compaction | [Queue](desktop-next-turn-queue.md), [settings](desktop-next-turn-settings.md), [compaction state](../../desktop/src/renderer/session/threadCompaction.ts) | [Settings](../../desktop/src/renderer/conversation/NextTurnSettings.tsx) and [compaction control](../../desktop/src/renderer/conversation/ThreadCompactionControl.tsx) | Fake screen tests: [queue](../../desktop/test/e2e/next-turn-queue.mjs), [settings](../../desktop/test/e2e/next-turn-settings.mjs), [compaction](../../desktop/test/e2e/thread-compaction.mjs). Approval/sandbox selection remains [#2832](https://github.com/RefinedStone/codex-exec-loop/issues/2832) | Source |
| Task criteria, evidence, host verification, and PR results ([plan 24](../plan/24-akra-evidence-harness.md)) | [Acceptance](task-acceptance.md), [verification](task-verification.md), [delivery](task-delivery-evidence.md) | [Criteria](../../desktop/src/renderer/kernel/TaskCriteriaEditor.tsx), [verification](../../desktop/src/renderer/kernel/TaskVerificationView.tsx), [results](../../desktop/src/renderer/kernel/TaskResultView.tsx) | [Task authoring](../../desktop/test/e2e/task-authoring.mjs), [results](../../desktop/test/e2e/task-results.mjs), [waiver](../../desktop/test/e2e/task-criterion-waiver.mjs). Integrated acceptance remains [#2809](https://github.com/RefinedStone/codex-exec-loop/issues/2809) | Source |
| Issue drafts, masked publication, and Vault restoration ([#2414](https://github.com/RefinedStone/codex-exec-loop/issues/2414)) | [Gateway issue drafts](../../src/adapter/inbound/gateway/issue_draft.rs), [Vault unlock](evidence-vault-unlock.md), [Windows validator](issue-validator-windows.md) | [Draft panel](../../desktop/src/renderer/work/IssueDraftPanel.tsx), [creation panel](../../desktop/src/renderer/work/IssueCreationPanel.tsx) | [Draft](../../desktop/test/e2e/issue-draft.mjs), [restore](../../desktop/test/e2e/vault-restore.mjs); [real OS evidence](../validation/vault-real-os-manual.md), [Windows #2724](https://github.com/RefinedStone/codex-exec-loop/issues/2724) and [combined #2705](https://github.com/RefinedStone/codex-exec-loop/issues/2705) remain distinct gates | Source |
| Git review and graph ([plan 27](../plan/27-akra-git-graph.md)) | [Gateway Git API](../../src/adapter/inbound/gateway/git.rs) | [Git graph](../../desktop/src/renderer/git/GitGraphPanel.tsx) | [Graph screen test](../../desktop/test/e2e/git-graph.mjs); cherry-pick [#2847](https://github.com/RefinedStone/codex-exec-loop/issues/2847), protection [#2848](https://github.com/RefinedStone/codex-exec-loop/issues/2848), batch rebase [#2849](https://github.com/RefinedStone/codex-exec-loop/issues/2849), and controls [#2851](https://github.com/RefinedStone/codex-exec-loop/issues/2851) / [#2852](https://github.com/RefinedStone/codex-exec-loop/issues/2852) remain | Source |
| Browser panel and agent browser ([plan 17 R9](../plan/17-akra-desktop/roadmap/R9-agent-browser-and-screenshots.md)) | [Main-process browser bridge](../../desktop/src/main/browserAgentService.ts) and shared bridge boundary | Browser panel in the real Desktop app; the blueprint remains separate mock UI | [Browser](../../desktop/test/e2e/browser.mjs) and [automation](../../desktop/test/e2e/browserAutomation.mjs) tests exist. These do not prove every external-site login or all real OS cases in [#2846](https://github.com/RefinedStone/codex-exec-loop/issues/2846) | Source |
| External work documents and MCP ([plans 21/22](../plan/22-akra-work-context.md)) | [Context API](../../src/adapter/inbound/gateway/context.rs), [MCP API](../../src/adapter/inbound/gateway/mcp.rs) | [Documents](../../desktop/src/renderer/work/DocumentsPanel.tsx), [MCP write approvals](../../desktop/src/renderer/conversation/McpWriteApprovals.tsx) | [Documents screen test](../../desktop/test/e2e/documents-panel.mjs); actual provider accounts remain [#2860](https://github.com/RefinedStone/codex-exec-loop/issues/2860), context freshness/delivery [#2823–#2829](https://github.com/RefinedStone/codex-exec-loop/issues/2823) | Source |
| Local diagnostics | [Diagnostic contract](desktop-local-diagnostics.md) | [Diagnostic dialog](../../desktop/src/renderer/views/DiagnosticsDialog.tsx) | [Fake screen test](../../desktop/test/e2e/diagnostics.mjs); implementation/evidence in [#2780](https://github.com/RefinedStone/codex-exec-loop/pull/2780) | Source |
| Attention (A02) | [Kernel attention query](../../src/adapter/inbound/kernel_protocol/attention.rs) | [Desktop attention feed](../../desktop/src/renderer/kernel/useAttentionSignals.ts), response badge, and workspace overview | [Fake workspace overview](../../desktop/test/e2e/attention-fleet.mjs) and [badge](../../desktop/test/e2e/attention-badge.mjs). Task-flow integration is tracked in [#3412](https://github.com/RefinedStone/akra-desktop/issues/3412). | Source |
| Gateway-owned kernel (A04, K6) | [TUI entry](../../src/adapter/inbound/tui/app/shell_entrypoint.rs) attaches through the Gateway. The kernel rejects unrecorded writes beside a legacy TUI owner. | TUI reads the shared kernel. The Desktop and CLI use the same kernel boundary for supported commands. | [K6-2](https://github.com/RefinedStone/akra-desktop/issues/2799), [K6-3](https://github.com/RefinedStone/akra-desktop/issues/2800), and [entry boundaries](../../tests/architecture_boundaries.rs). | Source |
| Isolated conversation workspace (A07-1) | [Prepare and query a worktree](conversation-workspace.md) | [New conversation workspace selector](../../desktop/src/renderer/session/isolatedWorkspace.ts) | [Retry and recovery tests](../../desktop/test/isolatedWorkspace.test.ts). Preparation and thread creation have separate results. | Source |
| Fixed kernel scenario replay (A11) | [Versioned scenario and replay procedure](../validation/kernel-scenario-replay.md) | Runs through the kernel simulation test. | The test feeds fixed commands, effect results, and time to the kernel loop. | Development test |
| Task token observations (R01) | [`task_usage` in the kernel specification](../../schema/akra-kernel-spec.json) | `akra kernel query task_usage --task-id <id> --json` | [#2771](https://github.com/RefinedStone/akra-desktop/issues/2771) records observed lower bounds and missing coverage. Missing usage stays unknown. | Source |

Outstanding real OS checks remain in the [Desktop manual matrix](../validation/desktop-manual-os-checklist.md).
[#2846](https://github.com/RefinedStone/akra-desktop/issues/2846)

`parallel.evidence_mode` defaults to `observe`. A user must select `enforce` to hold delivery for
missing required evidence. The current `GitDiffCheckV1` recipe checks whitespace/conflict markers;
it does not prove a build or functional test. See the [delivery contract](task-delivery-evidence.md).

The [runtime capability contract](runtime-capabilities.md) describes supported engine operations.
A future backend or a blueprint screen is not a working production engine or UI. Plan 17's old
P2/R9 milestones are historical planning records; use the paths and evidence above to assess the
current implementation.

## Install and Start the Source Desktop

Use a source checkout of the `prerelease` branch with the Rust toolchain declared in
[rust-toolchain.toml](../../rust-toolchain.toml), Node/npm, official Codex CLI, and `codex login`
already prepared. From that checkout:

```sh
git switch prerelease
npm --prefix desktop ci
npm --prefix desktop run dev
```

The [predev script](../../desktop/scripts/prepare-dev.mjs) prepares Electron and builds
`akra-gateway`. Desktop starts/connects to the Gateway; choose a workspace in the app. If an
explicit `AKRA_GATEWAY_ENDPOINT` or `AKRA_GATEWAY_BIN` is supplied, predev skips its Gateway build.
The [Desktop guide](../../desktop/AGENTS.md) documents the development overrides.

This procedure is a source entry path checked against the scripts. This documentation update did
not launch the app, run a model turn, or certify an installed upgrade. `npm install -g
@refinedstone/akra` installs the published TUI/CLI launcher, not Desktop.

## Release and Rename Boundaries

| Channel / change | Implemented or published state | Remaining proof or action |
| --- | --- | --- |
| Published GitHub release | Latest release observed on the audit date: [v1.3.5](https://github.com/RefinedStone/codex-exec-loop/releases/tag/v1.3.5), published 2026-06-20, titled `codex-exec-loop-native v1.3.5` | It predates this branch's rebranding and Desktop work |
| Native/npm release candidate | [#2742](https://github.com/RefinedStone/codex-exec-loop/pull/2742) changes binary/archive names to `akra-ade`; `@refinedstone/akra` and command `akra` remain | [#2589](https://github.com/RefinedStone/codex-exec-loop/issues/2589): representative release artifacts and supported installation/upgrade checks; no new publication is claimed |
| Desktop | Development installers passed on Windows x64 (NSIS) and macOS arm64 (DMG). The macOS test launched the packaged app with a test Gateway and installed and ran the bundled Tunnel on a fresh profile. [Windows #3354](https://github.com/RefinedStone/akra-desktop/pull/3354) · [macOS #3432](https://github.com/RefinedStone/akra-desktop/pull/3432) | Release signing, macOS notarization and update delivery remain in [R8](../plan/17-akra-desktop/roadmap/R8-packaging-and-operations.md). Release-candidate installation and upgrade verification remain in [#2589](https://github.com/RefinedStone/akra-desktop/issues/2589). |
| Data and credentials | [#2732](https://github.com/RefinedStone/codex-exec-loop/pull/2732), [#2737](https://github.com/RefinedStone/codex-exec-loop/pull/2737), [#2743](https://github.com/RefinedStone/codex-exec-loop/pull/2743), [#2782](https://github.com/RefinedStone/codex-exec-loop/pull/2782) implement the N2 transition | [Naming and compatibility evidence](naming.md) separates fake/unit/macOS temporary-data proof from unverified OS credential decryption and old-binary upgrades; tracked by [#2588](https://github.com/RefinedStone/codex-exec-loop/issues/2588) |
| Source policy and notices | [L1 decisions](../plan/32-akra-ade-source-policy.md), [LICENSE](../../LICENSE), [contribution policy](../../CONTRIBUTING.md), [third-party notices](../../THIRD_PARTY_NOTICES/README.md) applied by [#2739](https://github.com/RefinedStone/codex-exec-loop/pull/2739) | L2 archive/npm staging contracts passed in the CI run below. Final release-profile installation and upgrade proof remains R1. External contribution terms remain undecided; external PRs are not accepted under the current documented policy |
| GitHub repository name | 2026-12-07 identity readback: `RefinedStone/akra-desktop`, repository ID `1201646585`; the old `RefinedStone/codex-exec-loop` path resolves to the same repository | [G1 #2591](https://github.com/RefinedStone/akra-desktop/issues/2591) aligns active references with this name and records the verified consumer scope. This row updates repository identity only. |

L2 packaging evidence: [Node staging checks](https://github.com/RefinedStone/codex-exec-loop/actions/runs/45909896894/job/140215516270)
and [Rust archive checks](https://github.com/RefinedStone/codex-exec-loop/actions/runs/45909896894/job/140215516446)
passed at `e3c181c5e`. They inspected fixture archives and packages for the project license and
required notices. The result applies to that commit. Release artifact and upgrade verification
remains in [#2589](https://github.com/RefinedStone/akra-desktop/issues/2589).

The existing [release runbook](../plan/13-native-packaging-and-operator-runbook.md) and
[naming contract](naming.md) own packaging, compatibility and recovery details. Historic tags,
release assets and third-party notices retain their original identity.

## Ownership and Follow-Up

[D1 #2590](https://github.com/RefinedStone/codex-exec-loop/issues/2590) owns the entry-document
corrections, this small status map and its Korean translation. It covers the factual contradictions
and minimal state tracking of [#2481 R03](https://github.com/RefinedStone/codex-exec-loop/issues/2481);
outstanding product and release checks are linked above. The conditional follow-up for automated
status checks lives in the survey backlog. [#2794](https://github.com/RefinedStone/akra-desktop/issues/2794)

Each feature PR that changes a row updates its code/evidence links and both language versions.
Existing protocol generation and CI-scope checks remain the machine-verifiable sources. Do not add
tests that merely assert this prose, or turn a test-file link into a claim that it passed.
