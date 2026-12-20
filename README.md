# Akra ADE

[한국어](docs/ko/README.md) · [Run Desktop](#run-desktop) · [Try a replay](#try-a-replay) · [Documentation](docs/README.md) · [Report a problem](CONTRIBUTING.md)

**Review Codex work alongside the Git diff.** Akra Desktop keeps the conversation, the changed
lines and the pull request history together. When a worker says a task passed, you can check
what actually ran on the host before you merge.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/desktop-review.png">
  <img alt="Akra Desktop showing a retry fix in queue.ts beside a conversation about conflicting check results" src="docs/images/desktop-review-light.png">
</picture>

*Desktop on Windows with a sample Git repository and a simulated conversation. The interface is in Korean.*

## Review a change

Suppose a client loses the response to a pause request. A retry must return the same job.
Here is how to review that fix in Akra.

1. **Isolate the patch.** Start a conversation in a [separate Git worktree](docs/reference/conversation-workspace.md). Keep your original checkout available for other work.
2. **Inspect the changes.** Open **변경** (Changes) beside the conversation. Compare the working tree with HEAD. Review and stage individual hunks.
3. **Check the result.** Open **Akra → 작업 편집** (Edit task), select the task and expand **실행 · 검증 · PR 결과**. The [results view](desktop/test/e2e/task-results.mjs) separates worker reports, host checks, human waivers and recorded merges.

A worker can report success while a host check fails. Parallel delivery records that difference
by default (`observe`). With [`enforce`](docs/reference/task-delivery-evidence.md), a required
criterion needs current host verification or an explicit human waiver. A whitespace check alone
cannot verify the retry behavior.

## Run Desktop

**Windows x64** · Look for the `win-x64.exe` installer in [GitHub Releases](https://github.com/RefinedStone/akra-desktop/releases).
Check the version, SHA-256 checksum and signing status in the release notes. If the installer is
unavailable, or you use macOS or Linux, follow the source instructions below.

The native archives and [npm package](https://www.npmjs.com/package/@refinedstone/akra) install
the CLI. Version 2 retires the fullscreen terminal interface. Run `akra --help` for the current
commands. Use Desktop for the interactive workspace.

### From source

Use Git, the [pinned Rust toolchain](rust-toolchain.toml), Node.js 22.12+ with npm, and the
[official Codex CLI](https://github.com/openai/codex) on your PATH. Run `codex login` first.
On Linux, make sure Codex can use `bwrap`.

```sh
git clone --branch main https://github.com/RefinedStone/akra-desktop.git
cd akra-desktop
npm --prefix desktop ci
npm --prefix desktop run dev
```

The [startup script](desktop/scripts/prepare-dev.mjs) prepares Electron and builds the Rust
Gateway and CLI. The first build can take several minutes. Open a local conversation in Desktop.
Select **변경** (Changes) to inspect edits in that conversation's working directory.

To explore the interface with sample data, run `npm --prefix desktop run scenario -- 43-dot-delegation`
after `npm ci` in `desktop/`. This [browser demo](desktop/scenarios/43-dot-delegation/scenario.ts)
shows a delegated task from submission to result. It uses simulated responses and needs no Codex login.

`main` tracks validated development commits. The default branch, `prerelease`, receives
[separately tested snapshots](docs/reference/ci-branch-strategy.md). For an existing checkout,
read the [migration notes](docs/reference/naming.md) before opening an older workspace.

## Try a replay

With Rust installed, run this from the repository root. You can skip Desktop setup and Codex login.

```sh
cargo test --locked --lib kernel_simulation_replay_fixture_or_file
```

The test feeds [a recorded sequence of inputs](src/composition/kernel_host/simulation/replay/fixtures/manual-turn-v1.json)
to the real repository kernel with a simulated clock and worker. It checks that a manual turn
finishes and automatic follow-up stops. Expect one passing test. No model request is sent.
[Replay guide](docs/validation/kernel-scenario-replay.md)

## How Akra works

The local `akra-gateway` connects to `codex app-server`. It hosts one kernel per repository.
Desktop and the `akra` CLI share that kernel's decisions. Linked worktrees share planning state.
A fresh clone has its own state. The kernel stores planning data under `~/.akra/projects/`
by default. Keep local logs and locks in `.akra/runtime/` out of version control.

| To inspect | Start here |
| --- | --- |
| CLI commands and JSON output | `cargo run --locked --bin akra -- --help` or [command reference](docs/reference/current-product.md) |
| Protocol and state ownership | [Kernel schema](schema/akra-kernel-spec.json) · [Architecture](docs/reference/architecture.md) |
| Local settings and diagnostics | [Configuration](docs/reference/configuration.md) · [Security policy](SECURITY.md) |
| Development and validation | [Developer guide](docs/reference/development.md) · [Test records](docs/validation/README.md) · [.gemini/styleguide.md](.gemini/styleguide.md) |

## Maintenance and feedback

[Merged changes](https://github.com/RefinedStone/akra-desktop/pulls?q=is%3Apr+is%3Amerged+base%3Adev) · [Integration checks](https://github.com/RefinedStone/akra-desktop/actions/workflows/dev-after-merge.yml) · [Open issues](https://github.com/RefinedStone/akra-desktop/issues)

[RefinedStone](https://github.com/RefinedStone) maintains Akra ADE. Follow a real retry fix
from [issue #3737](https://github.com/RefinedStone/akra-desktop/issues/3737) through
[Codex review and the maintainer's response](https://github.com/RefinedStone/akra-desktop/pull/3753#discussion_r4930612264)
to the [two-client regression test](https://github.com/RefinedStone/akra-desktop/pull/3764).
For release work, see the [Windows](https://github.com/RefinedStone/akra-desktop/pull/3354)
and [macOS](https://github.com/RefinedStone/akra-desktop/pull/3432) installer checks and
[remaining upgrade tests](https://github.com/RefinedStone/akra-desktop/issues/2589).

[Report a bug or suggest a change](https://github.com/RefinedStone/akra-desktop/issues/new/choose) ·
[Ask a question](https://github.com/RefinedStone/akra-desktop/discussions) ·
[Report a vulnerability privately](SECURITY.md)

## License

Akra ADE is **source-available** under the [Akra ADE Source License](LICENSE).
You may run unmodified copies for personal or business use. You may modify a copy for your own
noncommercial use. You may not distribute a modified version or use it commercially.
Redistributing the original outside a GitHub fork requires prior written permission.
Earlier releases keep their original terms.
[Contribution policy](CONTRIBUTING.md) · [Third-party notices](THIRD_PARTY_NOTICES/README.md)
