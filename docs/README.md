# Documentation Map

[한국어](ko/docs-map.md)

Use this page to select one source of truth. Current implementation references are compact and
bilingual. Executable validation contracts stay separate because repository tests parse their
markers and inventories. Future plans carry an explicit status; competitor research keeps one
current pinned brief per product.

## Current Implementation

| Need | Canonical document | Korean |
| --- | --- | --- |
| Implementation, UI, verification, releases, and remaining work | [reference/product-status.md](reference/product-status.md) | [ko/reference/product-status.md](ko/reference/product-status.md) |
| Product surfaces, commands, planning, parallel flow, limits | [reference/current-product.md](reference/current-product.md) | [ko/reference/current-product.md](ko/reference/current-product.md) |
| Global, project, environment, and command-line configuration | [reference/configuration.md](reference/configuration.md) | [ko/reference/configuration.md](ko/reference/configuration.md) |
| Layer ownership, state authority, security boundaries | [reference/architecture.md](reference/architecture.md) | [ko/reference/architecture.md](ko/reference/architecture.md) |
| Repository map, coding rules, tests, worktrees, GitHub delivery | [reference/development.md](reference/development.md) | [ko/reference/development.md](ko/reference/development.md) |
| Admin game frontend runtime and renderer | [reference/admin-game-frontend.md](reference/admin-game-frontend.md) | [ko/reference/admin-game-frontend.md](ko/reference/admin-game-frontend.md) |
| Post-merge validation rollout, evidence, and rollback | [reference/pr-validation-rollout.md](reference/pr-validation-rollout.md) | [ko/reference/pr-validation-rollout.md](ko/reference/pr-validation-rollout.md) |
| Install and first run | [../README.md](../README.md) | [ko/README.md](ko/README.md) |
| Native packaging and publication | [plan/13-native-packaging-and-operator-runbook.md](plan/13-native-packaging-and-operator-runbook.md) | [ko/reference/release.md](ko/reference/release.md) |

## TUI and Validation Contracts

These files are intentionally separate from the narrative references. Architecture tests check
their exact headings, phrases, surface rows, or test-entrypoint inventory.

- [design/07-tui-layered-architecture-and-aesthetic-contract.md](design/07-tui-layered-architecture-and-aesthetic-contract.md): TUI layer and visual ownership ([한국어](ko/reference/tui-contract.md))
- [plan/12-platform-validation-matrix.md](plan/12-platform-validation-matrix.md): required platform rows and capture profiles ([한국어](ko/reference/validation.md))
- [validation/terminal-ui-testing-methodology.md](validation/terminal-ui-testing-methodology.md): automated and manual proof method ([한국어](ko/reference/validation.md))
- [validation/tui-coverage-matrix.md](validation/tui-coverage-matrix.md): code-mapped TUI test inventory ([한국어 안내](ko/reference/validation.md))
- [validation/README.md](validation/README.md): checked-in evidence and capture commands

## Plans and External Research

The following content is not implementation truth:

- [plan/33-akra-desktop-user-flows.md](plan/33-akra-desktop-user-flows.md): proposed: Akra Desktop user flows in seven stages (hand off, watch, answer, review, deliver, wrap up, return) compared with the documented flows of the Codex app, Claude Code Desktop, Cursor, Conductor, Antigravity, Orca, and T3 Code; the breaks in Akra, the screens to change, and the blueprint mock of them (Korean)
- [plan/34-akra-extension-unified-protocol.md](plan/34-akra-extension-unified-protocol.md): proposed: one registration and call contract for every Desktop extension, the tech blog moved onto the common host as version 3, generated payload types, and two-way operation where the conversation model calls extensions under an `allow`/`confirm`/`deny` policy and extensions hand user-confirmed grants back to the conversation (Korean)
- [plan/36-akra-agent-interactive-desktop.md](plan/36-akra-agent-interactive-desktop.md): proposed: the conversation model reads the Desktop screen, opens panels, fills input fields, asks with forms, and draws cards through a per-thread MCP server on the browser bridge; the model prepares and a person commits, and approval surfaces cannot be reached; slices AU1 to AU11 (Korean)
- [plan/29-akra-delegated-execution.md](plan/29-akra-delegated-execution.md): proposed: delegated execution; a feature submits one job, a route policy selects an agent backend (ChatGPT chat through the Desktop browser, an isolated Codex thread) by priority, every backend reports delivery, progress, interruption, and result through one contract, and a blocked backend falls back to the next one; the ChatGPT backend imports a core library split out of akra-tunnel; slice documents `29-d1` to `29-d7`, and a reference study of codex-chatgpt-web's hidden-browser automation `29-ref-codex-chatgpt-web` (Korean)
- [plan/37-chatgpt-thread-mirror-poc.md](plan/37-chatgpt-thread-mirror-poc.md): proposed temporary PoC: rebuilds a ChatGPT web conversation and the local tools it called through the tunnel as a Codex app-server-shaped thread, served by a removable shim host behind the Gateway without Codex; borrows model, effort, and send control from codex-chatgpt-web and oracle; slices A0 to D2 with estimates, gates, and stop criteria (Korean)
- [plan/38-remote-tool-host.md](plan/38-remote-tool-host.md): proposed design in progress: lets a ChatGPT PoC thread pick the machine that runs its tunnel tools (this PC or another machine such as `tunnel-mac`), removes the "tunnel is on this PC" assumptions from the Desktop chat driver and the shim, and separates the Desktop chat home from the Tunnel launcher (Korean)
- [plan/43-dot-delegation-backend.md](plan/43-dot-delegation-backend.md): partly implemented (P1 to P3, checked on a real account 2026-12-17): a `dot_room` delegation backend; Akra sends a job envelope to the user's dot message room that asks for parallel subagents with a model and effort from the policy file and for replies to the envelope, and observes only those replies; the job finishes on the dot room thread's live completed turn; one dot job at a time in Akra's ledger and no dot-only daily limit (the shared daily submit budget applies); the account usage change is shown only; P4 is a conditional proposal (Korean)
- [plan/44-plan-screen-scenarios.md](plan/44-plan-screen-scenarios.md): partly implemented (S1–S4); every new plan ships UI design variants on top of the existing app with its core design: the existing app is the real renderer, the changed part is the plan's mock components placed in named slots, and the values follow the core logic through a typed screen scenario (a scenario `AkraBridge`, no Gateway); a person compares 2–3 variants and picks one, the picked variant sets the core scope, and a plan is approved only with the core design, the picked variant, and a variant-to-core scope table; plan 43 is re-applied with variants (S9); blueprint removal is reopened (Korean)
- [plan/45-dot-composer-send.md](plan/45-dot-composer-send.md): proposed, variant B picked; send the composer text of an open Codex conversation to the dot instead of Codex, with a per-send subagent model and effort from lists in the user policy (`dot_settings` on `submit_delegation`, kept apart from the dot binding check), the sent text, settings and sender on the delegation view; a Codex turn that Akra runs sends the same command through the `akra` CLI of its kernel skill, bound to its conversation by `CODEX_THREAD_ID`; the dot jobs stay out of the Codex conversation and show in a side panel (Korean)
- [plan/46-agent-harness-docs.md](plan/46-agent-harness-docs.md): in progress (H1 to H5 implemented: the document checker in `Dev Gate`, `AGENTS.md` as a map, and the `akra-deliver`, `akra-boundaries`, and `akra-gateway-probe` skills), all five decisions take the recommended option; the agent harness of this repository; `AGENTS.md` becomes a map of at most 100 lines, multi-step work procedures move into repository skills under `.agents/skills/` (linked from `.claude/skills/` for Claude Code) whose deterministic steps are scripts, rules move from prose into checks whose failure messages say how to fix them, a document checker in `Dev Gate` guards the map, the skills, and the plan status, and work procedures kept only in personal agent memory move into the repository; based on OpenAI's harness engineering post and the 2026 state of Codex, Claude Code, Agent Skills, and published evaluations (Korean)
- [plan/39-desktop-external-agent.md](plan/39-desktop-external-agent.md): proposed local CLI access to a user-linked Desktop window, with typed results and user confirmation for settings and thread changes (Korean)
- [plan/28-akra-issue-automation.md](plan/28-akra-issue-automation.md): proposed: issue automation; Akra collects issues from external trackers (GitHub first), triages them with a policy file, runs eligible issues through the planning queue and parallel delivery, and returns the result to the issue; autonomy levels (observe, propose, gated, auto), human gates, decision requests with deadlines, and an arbiter for unanswered requests (Korean)
- [plan/27-akra-git-graph.md](plan/27-akra-git-graph.md): proposed: a commit graph view and a git operation engine in the Akra daemon (plan, backup ref, undo, hard reset, cherry-pick, force push with an explicit lease, Akra-owned protected branch list) and the Desktop interaction design (Korean)
- [plan/26-akra-desktop-usability.md](plan/26-akra-desktop-usability.md): proposed: Akra Desktop usability gaps against the Codex app, Orca, and OmO Desktop (zoom, back and forward, context menus, window restore, notifications, composer, thread list) and the order to close them (Korean)
- [plan/24-akra-evidence-harness.md](plan/24-akra-evidence-harness.md): proposed: a task carries acceptance criteria, a criterion passes only with an evidence file that the kernel records against the code tree, unmet criteria block delivery, and Akra Desktop shows the criteria and the evidence (Korean)
- [plan/25-akra-cloud-agent-host.md](plan/25-akra-cloud-agent-host.md): proposed: the Gateway relays more than one app-server host, so Akra Desktop can read and message a cloud agent; it starts only when an official connection path exists (Korean)
- [plan/23-akra-attention-items.md](plan/23-akra-attention-items.md): proposed: the kernel decides one list of attention items (thread, task, pull request, repository) with a closed cause list; the sidebar groups, the reason line, and the completion card read it (Korean)
- [plan/22-akra-work-context.md](plan/22-akra-work-context.md): work context; Akra collects the external documents (Notion, Jira, GitHub) of a thread without the model and lists them in Desktop (step 1 shipped); change checks, path scopes, and on-demand delivery to the agent are proposed (Korean)
- [plan/21-akra-mcp-hub.md](plan/21-akra-mcp-hub.md): user-level MCP hub; the `akra mcp` CLI, the on-demand skill, the Gateway-resident engine, and the Desktop Notion panel shipped (Korean)
- [plan/20-akra-observe-and-offer.md](plan/20-akra-observe-and-offer.md): proposed overview: Akra observes plain Desktop conversations, recognizes events (for example a new PR), offers its features to the user, and acts on the answer; Codex keeps the transcript, Akra owns oversight and attention (Korean)
- [plan/19-akra-kernel-quality-goals.md](plan/19-akra-kernel-quality-goals.md): proposed quality goals for the Akra kernel (restart safety, reproducible races, self-description, concurrency as policy, engine neutrality) and the order to reach them (Korean)
- [plan/18-akra-kernel-architecture.md](plan/18-akra-kernel-architecture.md): approved kernel architecture where people and AI agents use one bidirectional command and event protocol (Korean)
- [plan/18-k1-headless-decision-loop.md](plan/18-k1-headless-decision-loop.md): proposed K1 steps that move decision rules and timers out of the TUI (Korean)
- [plan/17-akra-desktop/README.md](plan/17-akra-desktop/README.md): proposed Electron desktop client over a thin, always-on Codex app-server gateway (Korean)
- [plan/15-async-pr-ci-remediation-admin-rollout.md](plan/15-async-pr-ci-remediation-admin-rollout.md): proposed execution order for durable post-merge validation, remediation queueing, and the Akra Admin operations surface
- [plan/14-codex-for-oss-application.md](plan/14-codex-for-oss-application.md): future program application draft with explicitly archival metrics
- [competitive/README.md](competitive/README.md): current compact competitive snapshots, methodology, and cache/token study ([한국어 요약](ko/competitive/README.md))

Their own status and evidence dates control how they should be read.

## Historical Evidence

- `docs/validation/*.txt` and [validation/artifacts/](validation/artifacts/) contain reviewable
  validation evidence.
- [../artifacts/terminal-bridge-readiness-2026-04-23/](../artifacts/terminal-bridge-readiness-2026-04-23/) is historical feasibility evidence, not a current required-row pass.

One-off audits, completed status reports, stale training baselines, and empty coordination plans do
not belong in this map. Use Git history when their historical reasoning is needed.

## Maintenance Rules

- Update one canonical current reference instead of copying the same contract into several files.
- Keep the English source and its `docs/ko/` translation linked in both directions.
- Update translations in the same PR when current reference meaning changes.
- Keep one canonical competitor brief per product and a compact Korean index; replace stale
  snapshots in place.
- Do not promote future plans or competitor conclusions into shipped behavior.
- Do not hand-edit generated validation status counts; run the summary helpers against real records.
