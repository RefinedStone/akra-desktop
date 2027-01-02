# Current Product and Operator Contract

[한국어](../ko/reference/current-product.md)

This document is the canonical implemented-behavior reference for `prerelease`. Availability in a
published release is separate: see [Product Status](product-status.md) for code, UI, verification,
and distribution boundaries. Future work belongs in an explicitly proposed document, not here.

## Product Shape

- Akra ADE is a native-first Rust client over official `codex app-server` interfaces.
- The fullscreen terminal shell has been removed. Use Desktop for interactive work.
- `src/core` coordinates headless app commands, effects, completions, events, and snapshots;
  composition-owned `NativeClientRuntime` gives the kernel host one typed `CoreInput` dispatch boundary.
- CLI, Admin, Telegram, and automation adapters reuse application services instead of owning
  separate planning or parallel policy.
- Akra Desktop (`desktop/`, Electron) is a client of `akra-gateway`. It is a development build that
  runs from source; it is not part of the native archives or npm packages.

## Operator Surfaces

| Surface | Entry | Shipped behavior |
| --- | --- | --- |
| Conversation | Desktop | draft prompts, stream a turn and review approvals |
| Discovery | `akra describe --json` | inspect input and output schemas and retry rules |
| Queue | `akra queue` | inspect accepted and proposed work |
| Health | `akra doctor`, `akra status` | inspect planning authority without authoring |
| Configuration | `akra config` | inspect effective values and their origins; edit global or Git-worktree TOML settings |

## CLI output and migration

On this source revision plain `akra` prints help and exits with 0 without starting a
Gateway or creating a profile. Valid configuration overrides alone also print help.
This change does not alter an already installed release.

- Command results, including failures, default to JSON on both a terminal and a pipe.
  `--json` is still accepted. Put one output flag before or after the command, before
  the MCP child argument separator `--`. `--human` renders the same result as text.
- Keep parsing native kernel receipts, queries, MCP responses and planning-tool
  payloads as before. Desktop uses the same command/query types generated from
  `schema/akra-kernel-spec.json`; the CLI does not wrap them. `akra web watch` still
  flushes a JSON line per event. Interactive prompts and diagnostics use stderr.
- For existing text-report consumers (including `doctor`, `status`, `config`, and
  `planning-recovery`), add `--human` to keep line-oriented output, or read
  `{ok, exit_code, text}` from stdout. Example: `akra config path --human`.
  A failure before a report is available returns `error.message` with status 1.
  Standalone daemons are not report commands.
- `akra describe` exposes input/output schemas and `cli_output` for streams, exit codes
  and retry rules. Never retry by exit code alone or repeat a creation with unknown
  outcome. A successful receipt is not proof of terminal success.

## Which process starts?

| Command | Behavior |
| --- | --- |
| `akra` or `akra --help` | Prints help, exits 0, and does not create settings or start the Gateway. |
| `akra tui` | Unsupported; exits 1 without starting a runtime. |
| `akra-gateway` | Runs the standalone Gateway daemon in the foreground. |
| `akra gateway start --json` | Starts or reuses the current profile's daemon in the background. |
| `akra gateway stop --json` | Requests shutdown; active work and uncertain recovery block it. |

Interactive workflows now use Desktop. See [migration and preserved paths](../validation/tui-r7-retired-paths.md)
for operating examples and the separate follow-ups for unsupported actions.

## Empty conversation CLI

`akra kernel thread create_thread --workspace <directory> --json` opens a **blank** Codex
thread via the existing Gateway relay, with no prompt or turn. The success response has
`state: observed`, `thread_id`, and `workspace`. A lost creation reply returns
`state: unknown` and a nonzero exit code: **do not retry** creation automatically.
Instead call `akra kernel thread list_threads --workspace <directory> --json` and
explicitly select the intended ID. Check it with
`akra kernel thread read_thread --thread-id <id> --workspace <directory> --json` in that same workspace. Loaded empty CLI threads are also
merged into the Desktop and Gateway-kernel session catalogs until Codex persists them to
history, so subsequent kernel `submit_prompt` commands can resolve the new thread.
Optionally pass both `--model <model>` and `--effort <effort>` to `create_thread`.
The CLI checks the visible Codex catalog before creation. A verified response includes
`initial_settings`; a missing or mismatched settings receipt, including a noncanonical
thread ID, returns `unknown` instead.
Both report `turn_submitted: false`: this CLI invocation submitted no turn.
It does not independently count history; its follow-up lookup reads metadata only.
If uncertain, follow the same lookup steps and verify the settings in ADE before sending.
Recovering a blank thread before it appears in history requires the server to return
the CLI source marker in loaded-thread metadata.
These are initial thread defaults, not a one-turn override or an account binding.
A later resume or send can change them. Existing
kernel thread commands still handle prompts, steering, approvals, rename, stop and
auto-follow; unsupported commands are rejected by the kernel contract.

## Codex model and effort for one prompt (prototype only)

**Blocked: do not use this prototype on real threads.** Akra initializes
Codex without experimental APIs. The settings update required for restoration
is experimental in the pinned 0.144.0 protocol and the sampled 0.177.1 CLI.
The stable scripted peer rejects that method before a selected turn starts.
The positive fixtures model a hypothetical compatible peer, not a supported
live configuration. See [PR #3772](https://github.com/RefinedStone/akra-desktop/pull/3772).

The prototype adds optional `--model` and `--effort` flags to
`akra kernel thread submit_prompt`. Read the operation ID from the admission
receipt. Admission is not evidence of a successful turn. Reusing the same key
and command replays the receipt; changing the model or effort requires a new key.

- Omit both flags for the existing planning intake, queue and replay behavior.
  A prompt with either flag is a **direct conversation turn**. It never creates
  a Ready task or queued prompt that a generic worker or older kernel could run
  without the selection. Busy or parallel intake is refused, not deferred.
- An override requires a catalogued Codex thread in this workspace and both a
  saved model and effort that match the resumed thread. An unbound external
  thread, a partial preference, a mismatched directory or settings, or an
  unsupported runtime cannot start a selected turn.
- With only `--effort`, Akra uses the model observed on resume. With only
  `--model`, the selected model must advertise a supported default effort.
  Both values must appear in the visible catalog on the same connection.
  Akra accepts model IDs of 1–256 characters without whitespace or control
  characters. Its typed effort subset is `none`, `minimal`, `low`, `medium`,
  `high`, `xhigh`, `max`. New provider-specific levels are not accepted.
- Codex turn settings are sticky. Akra checks `thread/settings/update` before
  sending and reasserts the original pair on the same connection after the
  turn, including interruption or failure. This is not an atomic provider
  transaction: a disconnect or process crash can prevent restoration. If
  restoration fails, inspect the operation and thread instead of resending.
  Subsequent Akra turns with the saved binding reapply both stored values.
  The prototype leaves the preference unchanged and omits approval, reviewer
  and sandbox overrides on both resume and turn start. It cannot prove that
  the current account is the thread creator, that the provider will retain
  the exact thread policy, or that another ingress will not race an idle
  check. These need an account-bound baseline and a shared admission guard
  across Kernel and ADE before release.

## Kernel JSON CLI

`akra gateway start --json` starts the user profile's local Gateway or reuses its listening
endpoint. It returns the endpoint and a reuse flag. The daemon keeps running after this
CLI invocation exits. It does not stay in the start folder: its working directory is
`$AKRA_HOME/run`, so a worktree that started it can be deleted. A relative `CODEX_HOME` or
`AKRA_CHATS_CODEX_HOME` therefore starts at `$AKRA_HOME/run`; use an absolute path. At start the daemon makes
`$AKRA_HOME` private to the user when the configuration reader would refuse the folder. If the
previous Gateway is still stopping, the command waits for it and then starts a new one. A failed start returns a
JSON error with a code, such as `access_denied`, `launch_failed`, `daemon_exited`, or
`startup_timeout`.

ADE and local CLI runtime mutations can also start this daemon. Help, reads and stored
commands do not launch it. A remote target never launches a substitute local daemon.
`akra gateway stop --json` asks the local owner to release its locks and exit. It returns
`already_stopped: true` when no owner exists, or `gateway_busy` while clients, work,
recovery or resumable delegations remain. There is no force-stop fallback. With no such
activity the Gateway exits automatically after ten uninterrupted minutes of observed
idleness, checked at 30-second intervals. Disconnected writes still count until the
operation finishes. A failed recovery scan or unreadable active journal prevents both
automatic and requested stops. For a live local Codex process, the Gateway checks
loaded thread status without resuming threads or requesting turns. Only confirmed
idle threads allow shutdown. A supervised Web Host can restart its own profile's
Gateway, never a different forwarded pipe or socket.
Desktop has the same request as a button: Settings > Connections > "Akra Gateway" > "다시 시작". Desktop lets go of its
own connections, runs `akra-gateway --stop` (the same request; it prints `stopped` or `busy`), starts the new daemon, and
attaches again. Drafts, panels and the terminals in the app stay. When the answer is `busy`, the row says so and the same
Gateway goes on. An app with `AKRA_GATEWAY_ENDPOINT` did not start its Gateway, so it does not stop it
(`desktop/src/main/gatewayRestart.ts`).
Extension Query/list calls never launch the daemon;
only registered Command/Job calls can do so.

`akra describe --json` prints the embedded kernel specification without starting a kernel.
`akra kernel <scope> <command> --field value --json` sends a command through the shared
application command port. `--workspace <directory>` selects another workspace.
Command names, scopes, and input fields come from the specification.

`akra kernel query <name> --workspace <directory> --json` reads kernel state.
Use the same `--workspace <directory>` as the original request in
`akra kernel history --after <sequence> --workspace <directory> --wait --json` and
`akra kernel operation <op-id> --workspace <directory> --wait --json`. Repository event cursors
and operation IDs are local to that repository. Output is one JSON line. Exit codes are 0 for
acceptance, 2 for rejection, and 1 for invalid input or an unavailable connection. Acceptance is
not completion. For goal state use `akra kernel goal status <goal-id> --json` in the same Gateway
profile; use `akra gateway --help` for top-level lifecycle commands.

Mutations accept `--idempotency-key`. An omitted key is random and lasts for one invocation.
A missing receipt and a confirmed rejection differ. To recover a missing receipt, reconcile
first and replay only the identical keyed request with its original key. A recorded rejection
will replay the same rejection. Only when the returned steps allow a resend, use a new key
after the stated condition (for a busy prompt, wait until thread activity is empty).
Destructive commands require
`--confirm true`. When a command ends with an error, the output carries `idempotency_key`, and
`error.code` when the kernel answered with a JSON-RPC error. A missing confirmation
for reset all or delete_task exits 1; issue-form install needs_confirmation exits 2.
A successful operation lookup is not proof that the work succeeded: inspect its state.

The Gateway path uses a transient attachment. A transient last client releases an idle kernel
without the durable client's ten-minute grace. With no Gateway, stored commands run under a
command-owned repository lock without starting app-server, schedulers, or prompt recovery.
A runtime command can still return `kernel_unreachable` when a read finds no running Gateway,
another process owns the repository kernel, or an older Gateway refuses the attach request.
A failed launch is reported without replaying the command. An older TUI holding the
repository lock blocks an unrecorded reset; the current CLI does not start a local fullscreen owner.

An idle kernel that only this CLI started stops when the command ends. A kernel with remaining
work or confirmed Gated/Auto automation stays up. The session list is not persisted between
kernel instances. A `submit_prompt` for a thread that the kernel does not know makes the kernel read
the first page of the session list from the app-server before it decides, and the kernel stays up
during that read. A CLI prompt to a thread from that page is therefore accepted even when no other
client keeps the kernel up. The automatic follow-up
settings are kept: the kernel records them (`auto_follow_configured`) and the next Gateway kernel
restores the last record.

Stored commands do not need a kernel that is already running. They are the commands with `state: store` in `akra describe --json`, for example `reset_planning` and
`create_task`. The process that holds the repository lock runs them at once: the Gateway kernel,
or the command-only kernel when no Gateway runs or the running Gateway is an older version that
does not know the command. The answer of `create_task`, `update_task`, and `delete_task` comes
after the change: `result` (the task id and the new planning revision), `rejection`, or `failure`
(the cause, also in `command_completed.detail`); a failure exits with 1. `update_task` replaces
the fields of the task and `delete_task` needs `confirm: true`; both need
`expected_planning_revision`, and a different current revision rejects them with
`planning_revision_stale` and changes nothing. `planning_locked` rejects a command while another
change or parallel work holds the planning data. `akra kernel query planning` answers from the
store when no kernel runs, so a client can read the current revision. An object field goes as
JSON text: `akra kernel planning create_task --task '{"title":"..."}' --json`.

`hand_over_work` and the `handed_work` query are the kernel side of plan 65 C5; see
[Work that Akra hands over](#work-that-akra-hands-over).

The direction commands follow the same rules. `create_direction` makes the id from the title.
`update_direction` replaces the whole direction (a missing summary becomes the title and a
missing state becomes `active`) and fails when no direction has that id. `delete_direction`
needs `confirm: true` and also deletes the tasks of the direction; its `result` has
`removed_task_count` and `default_retained`. The default direction is kept
(`default_retained: true`). A direction needs one success criterion or more.

The admin sends its task and direction changes as these commands. The direction forms
(`/admin/directions/upsert`, `/admin/directions/delete`, the same paths below `/admin/akra`)
and the JSON routes (`/api/planning/directions`, `/api/planning/directions/delete`) make
`create_direction`, `update_direction`, or `delete_direction` and answer like the task routes
that follow. A direction update or delete needs `expected_planning_revision`. A direction
request with an id is an update: it does not make a new direction with that id. The task forms (`/admin/tasks/upsert`,
`/admin/tasks/delete`, the same paths below `/admin/akra`) and the JSON routes
(`/api/planning/tasks`, `/api/planning/tasks/delete`) make `create_task`, `update_task`, or
`delete_task`, and the record of the command has `caller: akra-admin`. The admin reads the page
values from the store after the command ends. A task delete now needs
`expected_planning_revision`, the same as a task update; the delete form sends the value that the
tasks page showed. When the kernel rejects a change (`planning_revision_stale`,
`planning_locked`), the admin answers 409, not 500: the JSON routes answer
`{ "reason", "message" }`, and the forms answer the tasks page again with the message as its
notice and the current values. Another failure of these routes is a 500 that carries its cause
(`{ "message" }`, or the tasks page with the cause as its notice). A folder that cannot have a
repository kernel (a repository without a primary checkout, a parallel slot worktree) can still
change tasks directly. In a kernel-capable repository, an existing writer lock blocks standalone
mutations, including when an old TUI owns the lock. Creating, saving, and validating a draft in the admin still runs
directly: a draft is a file that the operator edits, not planning data.

The file commands have no input. `export_planning_files` writes the stored support file into
the primary checkout of the repository as a file to edit and changes no planning data; its
`result` has `directory` and `paths`. `apply_planning_files` stores the edited file; when
planning changed after the export, it is rejected with `planning_revision_stale`. The admin
file routes (`/admin/files/export`, `/admin/files/apply`, `/api/planning/files/export`,
`/api/planning/files/apply`) send these commands. When the admin runs in another worktree of
the repository, the files are in the primary checkout and the notice names that folder. A
rejection of these routes is a 409 and another failure is a 500 that carries its cause.

`promote_draft` promotes a saved editor draft (`draft_name`, `kind`, and `direction_id` for a
direction detail draft) into active planning. `expected_planning_revision` is the revision that
the draft was made from; a different current revision rejects the command with
`planning_revision_stale`. A draft that fails validation changes nothing; the `result` has
`promoted_file_count`, `is_valid`, and the new `planning_revision` when the draft was promoted.
The admin promote routes (`/admin/drafts/{draft_name}/promote`,
`/api/planning/drafts/{draft_name}/promote`) first save the posted text into the draft, then send
this command with the revision that the admin kept when it made the draft. A rejection is a 409
with its message (the JSON `{ "reason", "message" }`, or the editor page with the message as its
notice).

`save_parallel_agent_profiles` replaces the parallel agent profiles (`profiles`) in the primary
checkout of the repository; an empty list restores the built-in profiles. The admin profile form
(`/admin/controls/agent-profiles`) sends it and reads the profiles from the same primary
checkout; a failure answers the controls page with its cause and a 500. The command fails on Windows, where custom profile files are not written.
Each profile has an `engine`: `codex` (the default) or `claude`. See [Claude workers](#claude-workers).

The planning reset of the other entrances also goes to the repository kernel. `akra reset`, the
admin reset (`/api/planning/reset`, `/admin/controls/reset`), and the Telegram `/reset` commands
send `reset_planning` through the same command port and wait for the end of that operation. The
record of the command names the entrance in `caller` (`akra-cli`, `akra-admin`, `akra-telegram`).
The text that each entrance shows did not change: the files that a reset rewrites and removes are
fixed for each target, and a failed reset shows the cause that the kernel recorded
(`command_completed.detail`, at most 300 characters). A folder that cannot have a repository
kernel (a repository without a primary checkout, a parallel slot worktree) still resets directly. The confirmation rule of the entrances did not change either: a queue
reset needs no confirmation, `directions` and `all` need one, and an unconfirmed request is refused
before it reaches the kernel. A legacy TUI lock does not bypass the command or recording boundary.

The generated `akra-kernel` skill is installed independently of MCP server registration and
registered through `skills/extraRoots/set`. Its source is `schema/akra-kernel-spec.json`.
`node scripts/generate-kernel-skill.mjs` prints the generated document; `--check` verifies the
shipped asset.

## Turn and Approval Flow

Desktop is the interactive surface. The Gateway carries the conversation stream, approvals and
provider outcomes; the kernel coordinates admitted operations and records their outcomes.
Neither an accepted input nor a successful receipt proves the turn finished. After reconnect,
use current conversation and approval state rather than assuming the previous request was lost.
The CLI exposes supported prompt, steer and approval commands according to `akra describe --json`;
inspect repository history and the operation receipt in the original workspace.

The default app-server execution profile is `approval=never`, `reviewer=none`, and
`sandbox=danger-full-access`. Main conversations, resumed threads, hidden planning workers, and
parallel workers use that same profile at both thread and turn boundaries. The project is still
marked untrusted in app-server configuration so repository-local configuration cannot silently
replace Akra's process contract.

Codex discovery still pins an absolute launcher, native interpreter, and canonical package script
before spawn. Ownership, ACL, or repository-boundary trust failures do not block the start by
default. Akra writes them only to the diagnostic trace (`AKRA_TRACE`). Launcher shape, native
format, absolute-path, and package-target validation still apply. A principal with mutation rights
can still replace a permissively accepted path before spawn. Set
`AKRA_REQUIRE_TRUSTED_CODEX_EXECUTABLE=1` to restore the strict fail-closed trust boundary and block
that exposure. An absent value or exact `0` keeps the permissive default, while any other value
rejects startup as invalid configuration.

Deployments can opt down with `AKRA_APP_SERVER_APPROVAL_POLICY`,
`AKRA_APP_SERVER_APPROVALS_REVIEWER`, and `AKRA_APP_SERVER_SANDBOX_MODE`. The former
`CODEX_EXEC_LOOP_APP_SERVER_*` names stop startup with a rename message. When approvals are enabled, only the interactive main
conversation can answer a reviewable command or bounded additional permission request. Use the
Desktop approval controls or the matching approval request IDs in the supported CLI decision.
When an approval or a question comes or goes, Desktop ignores mouse clicks on these cards for half a second, because the buttons
move. A double click never answers the next request. The keyboard is not blocked.
Timeout, interrupt, disconnect, invalid payloads, uninspectable file-change requests, and
unattended workers fail closed. No session-wide grant is cached. On the shared Gateway app-server, the
kernel answers only the requests of the turn that it runs, and it declines the approval requests of the
sub-agents that this turn started. It leaves every other request to the client that owns the turn.

## Planning Contract

- Planning follows `draft -> validate -> promote`.
- SQLite behind `PlanningTaskRepositoryPort` is the accepted task, direction, queue, claim, and
  runtime authority.
- `.akra/planning/` holds operator-authored details, prompts, staged drafts, exports, and
  rejected-write evidence. It is not the task-authority database. `.akra/runtime/` holds private
  locks, quarantine, and trace logs.
- The repository kernel lock owner moves a pre-#2588 `.codex-exec-loop/{planning,runtime,followups}`
  into `.akra/` with a directory rename before any planning read or write. It refuses to merge when
  both locations exist. Authority store schema 21 rewrites the stored `.codex-exec-loop/` path
  prefixes once, in the schema migration transaction.
- Builtin `next-task` and internal continuation execute only the accepted queue head.
- Proposed tasks remain visible but non-executable until accepted.
- Queue-idle behavior comes from accepted direction authority.
- Admin/API intake creates one validated `ready` task and never interrupts an `in_progress` task.
- `akra planning-tool` is the structured list/create/update boundary for automation callers.
- Tasks can carry user-owned acceptance criteria and a host-managed acceptance revision. The existing
  Kernel/admin mutation path applies planning revision CAS; worker task tools read criteria but cannot
  edit them. Legacy task documents remain readable. See [the acceptance contract](task-acceptance.md).
- Desktop can turn selected conversation text into an editable task draft. Explicit confirmation saves
  it as `awaiting_user` unless the user chooses "실행 대기" (`ready`); opening or editing the draft does not start a model turn. The state
  field of an open task also accepts a proposal, and finishes or cancels a task. It says before the save what will happen: parallel
  mode or auto-follow takes a `ready` task, and a finished task cannot be opened again. "대화로 시작" puts the title, description and
  criteria of a saved task that is not ready, running or finished in the draft of a new conversation in that repository. It sends nothing and
  does not change or link the task. The press reads the task and its worker runs again, and refuses a task that a worker still holds. The task window (plan 54) lists the tasks of the
  attached repository: open tasks first those that wait for the user, and finished tasks in a second list.
  Search covers both by title and task ID. Editing and the save bar are beside the list. A new criterion
  starts as a `command` criterion. The window asks before it drops unsaved edits (close, another task,
  or refresh) and keeps them when a read fails. The model can open an empty draft, but it can only
  prepare a press that would drop unsaved input (`desktop/src/renderer/kernel/TaskEditor.tsx`).
- The `list_tasks` kernel query reuses the existing planning-tool snapshot read and returns editable
  fields with the same planning revision. Updates preserve fields outside the editor and use that
  revision for compare-and-set. In-progress tasks remain protected by the host.
- A lost task-save reply is recovered through the original command key and operation record. Successful
  task mutations record only task ID and planning revision. Recovery is read-only; missing, expired,
  legacy or interrupted records leave the outcome unresolved and never create another task.
  Criteria storage does not execute validation or change the existing delivery gates.
- The Akra panel starts with what waits for a person in this repository, then the running work, then the next tasks
  (`desktop/src/renderer/kernel/KernelPanel.tsx`, `akraLooks.ts`). "확인할 것" joins the kernel's `attention` items with
  pending approvals, a blocked or failed PR validation, and stopped workers. Each line opens the place where the person
  acts. If the attention read fails, the panel says so and does not say that there is nothing to check. A task proposal
  is not in this list; the panel shows only the number of proposals. `ParallelAgent.task_id` joins a worker to its
  task, so that a task is on one line. Without the ID, the panel shows both lines. A line shows how many criteria are
  confirmed or waived and how many failed, and opens them in place. The panel and the result tab share one criteria list
  (`desktop/src/renderer/kernel/TaskEvidenceView.tsx`): an open criterion has its actions (check by Akra, open
  evidence, human verdict, waive), and IDs, SHAs and exact times are in "기록 정보". The parallel run state and its
  button stay in a bar at the bottom. The refresh button also reads the attention items again.
- The result tab of the task window reads stored execution, delivery and PR results. It answers each
  acceptance criterion first and names who confirmed it: Akra, a person, or only the worker's report.
  IDs and commit SHAs are in closed details (`desktop/src/renderer/kernel/TaskResultView.tsx`).
  The `task_result` query reuses the full task snapshot and existing authority records. Immutable
  validation sources and explicit remediation correlations keep completed tasks linked after queue
  pruning; titles and branches are never join keys. Related tasks open separately. Task status,
  host verification, worker reports, PR merge evidence and unknown external-issue closure are distinct
  facts. Missing lineage, unavailable reads and changed repository connections remain explicit.
- `prepare_evidence` / `record_evidence` bind worker-reported results to the current acceptance scope,
  running lease, host-observed Git tree and a bounded private artifact. `task_evidence` and the
  optional first page in `planning` distinguish current, stale, waived and unavailable observations.
  A criterion waiver requires an exact native Desktop Human confirmation. These records do not
  attest independent test execution or change delivery permission. See [task evidence](task-evidence.md).
- A user-owned command criterion can select `git_diff_check_v1`. The Runtime-only
  `request_task_verification` command reserves an attempt with five scope/request fields; the host
  runs its fixed Git diff check in a background worker and publishes a separate execution receipt.
  `host_verification` keeps current host results apart from worker reports and retains stale or
  unavailable facts without exposing raw output or private execution authority. A successful diff
  check covers new whitespace errors and conflict markers, can pass an empty diff, and does not
  attest a build or functional tests. Restart recovery records interruption instead of rerunning.
  The receipt itself grants no completion, dispatch or delivery permission. See
  [host task verification](task-verification.md).
- Task delivery checks essential criteria before source push, PR creation and integration push,
  including ordinary Tasks without WorkOrder lineage. `parallel.evidence_mode = "observe"` is
  the default and records assessments; explicit `enforce` requires current host verification or
  an exact Human criterion waiver. Reported Pass and stale/missing host results do not qualify.
  The canonical repository's effective policy or configuration error is pinned until process
  restart. Frozen source, integration base/result tree and exact push OID remain bound to the
  assessment. Done, dispatch, PR human review, Spec approval and Auto authority are unchanged.
  See [delivery evidence](task-delivery-evidence.md).
- Hidden planning workers inherit the active app-server execution profile. Their developer
  contract remains planning-only, and the host validates and applies their structured commands.

Authority lives below `${AKRA_HOME:-~/.akra}/projects/<project>/runtime/planning-authority.db` for
both Git and non-Git workspaces. Git repositories use a private incarnation marker in the canonical
Git common directory so linked worktrees share one authority and independent clones do not.

## Issue Automation Execution

Jira Cloud 이슈 수집과 피드백은 명시적인 Cloud/project/account/저장소 바인딩을 사용한다.
작업 시작은 Propose와 Native Human 확인으로 제한하며, PR 조회 미지원은 Unknown으로 유지한다.
구성 예제, description 템플릿, 선택적인 숫자 ID 전이와 토큰 교체 계약은
[Jira Cloud 이슈 자동화](issue-jira-cloud.md)를 따른다.
Linear는 저장소 파일이 선택한 팀만 수집하고 같은 Propose·Native Human Start 상한을 쓴다.
`branchName`은 슬롯 브랜치의 힌트이며, 구성과 계약은 [Linear 이슈 자동화](issue-linear.md)를 따른다.

Implementation scope: IA4-1 ([#2551](https://github.com/RefinedStone/codex-exec-loop/issues/2551)),
on the [#2638 PR branch](https://github.com/RefinedStone/codex-exec-loop/pull/2638).
The implementation and its parent chain were integrated into prerelease on 2026-11-22;
[plan 28](../plan/28-akra-issue-automation.md#ia4-조각-상태) tracks the remaining slices.

The issue coordinator reads the existing work order's task lineage, worker sessions, and PR
validation facts through a neutral execution port. It projects queued, running, in-review, and
integrated work into the issue ledger. Local tracking runs separately from remote issue collection,
including while collection is off. Tracking an existing fact grants no new execution or delivery
permission; those actions retain current policy, source, gate, and control checks.
Accepted progress produces `issue_execution_progressed`; the first trusted integration produces
`issue_integrated`.

Execution, verification, and publication counts are separate. Stable execution and terminal receipt
identities prevent repeated observations and restarts from counting the same fact twice. Execution
counts advance for new execution receipts; only new `observe_again` or `queue_recovery` terminal
receipts advance verification counts.
`budget.max_attempts` applies to implementation attempts, including supplemental tasks, at durable
execution admission. An answer that resumes the same logical task consumes no additional
implementation attempt. When rework is still needed at the execution limit, the issue becomes
`failed` and requires human recovery. Publication attempts are counted by the durable feedback send journal, separately from these execution facts
(see [Issue Automation Feedback](#issue-automation-feedback)).

| Terminal classification | Execution response |
| --- | --- |
| `rework_needed` | Existing PR validation admits the supplemental task and work-order lineage atomically, within the work's execution limit. |
| `observe_again` | A durable recovery receipt registers a fresh validation successor for another observation. |
| `queue_recovery` | Recover the existing remediation queue using its original idempotency key and task correlation. |
| `contract_recovery`, `identity_conflict`, `pull_request_closed` | Open a human recovery decision; no automatic implementation retry. |

Recovery binds the original terminal record and observation revision. A repeated request reuses its
receipt and successor, preserving the original terminal and existing PR-validation FSM. A new
observation attempt has a distinct identity. Verification recovery does not consume an
implementation attempt.

An `awaiting_user` task opens one decision for the exact pending question. Its worktree and session
remain available for continuation. Replying requires a verified human confirmation and nonblank
shared answer text. The persisted continuation claim checks the question's task, session, thread,
worktree, lease generation, and current authorization before sending to that same thread. It never
falls back to a new thread. An uncertain send remains `unknown` and is not automatically resent. When
the worker stops before it asks for the turn, the answer was certainly not sent: it becomes
`not_started`, and the same question opens a new decision for the kept worktree and session.
Opening “my conversation” selects the confirmed current thread or a shared-copy draft; takeover
and sending a turn remain explicit actions. An ambiguous conversation identity remains unavailable.

A running issue worker can also ask a choice question with `akra kernel issue ask_issue_decision`
(IA8-1, [#2566](https://github.com/RefinedStone/codex-exec-loop/issues/2566)). The command takes the
worktree's current branch, a question, 2 to 32 options, and an optional recommendation. It takes no
issue number: the server finds the running lease of that branch, its thread, and the work order's
issue. The question and labels pass the same shared-copy policy as other decisions, and each option
has a fixed effect text. The command records the asking connection, opens an `agent_question`
decision card, and marks the task `awaiting_user` for that lease generation. The worker then ends its
turn; the existing preserve path keeps the thread and worktree. No second awaiting_user card opens for
that wait. Sending the same question again returns the same card. Each issue has at most one open
agent question; another question is rejected with `issue_question_limit` and its `next` steps. The
asking connection cannot answer its own question (`own_issue_question`), and every answer still needs a
verified human confirmation. The answer is sent once to the same thread through the continuation
claim above, as the question, the selected option, and the optional shared note. The generated
`akra-kernel` skill describes this usage.

Trusted integration is an immutable work fact. It fixes execution progress at `done`, separately
from the provider issue's open/closed state. Later `observe_again` recovery preserves that state and
the original integration identity while observing post-merge validation. It creates no new
implementation task; post-integration queue recovery is blocked. A previously exhausted `failed`
issue may become `done` when trusted integration arrives, while cancellation and the held flag are
preserved.

Desktop execution tracking and provider closing follow the contracts below. The combined
[flow validation](#issue-automation-flow-validation) (#2555) passed its automated regressions
and the live macOS test through PR delivery and status comment update.

### Gated Start and Budgets

IA5-1 ([#2556](https://github.com/RefinedStone/codex-exec-loop/issues/2556)) adds an explicit
runtime Gated choice. Its first selection requires native confirmation of automatic starts.
A file-only `gated` or `auto` request without that runtime choice is limited to Propose or lower;
the file itself is unchanged. Runtime Gated remains subject to user and repository caps (including
an existing Propose cap on a public repository), actor trust, protected paths, and human-required rules.

An eligible Ready issue is admitted automatically only when its effective level is Gated or Auto and its risk
class's Start gate is `auto`. This records policy authority, without fabricating a human decision.
A `human` Start gate still needs the current human decision; Gated delivery and integration also
retain human review.

| Budget | Enforcement |
| --- | --- |
| `max_running` (default 2) | Atomic admission counts all nonterminal work reservations in the workspace, including queued, running, in-review, and admitted work not yet submitted. Human and policy starts share the limit. |
| `max_started_per_day` (default 5) | Counts first work admissions within each UTC day. Reconnection, acknowledgement recovery, and restart do not charge that work again. |
| `max_attempts` (default 3) | Limits implementation attempts per issue work, including supplemental tasks, at execution admission. |

Repository settings can only lower the user limits. Omitted limits retain their built-in defaults;
zero prevents a new start. An unstarted issue blocked by a budget stays Ready with
`budget_exhausted`. Budget waiting is a separate projection, so another issue's budget use does not
change an existing approval's fingerprint.

Gated selection and issue Start do not enable the global parallel pool. Work may be registered
while it is off and remains `ExecutionDisabled` until parallel execution is explicitly enabled.
Execution limits are installed before dispatch permission is granted.

An already running kernel stays resident after its clients leave while its confirmed, validated
effective autonomy is Gated/Auto. Observe/Propose collection alone keeps the existing idle-unload
behavior. This lifecycle decision grants no execution permission; admission and dispatch still
validate current policy. Gateway 재시작 시에는 같은 authority 홈의 후보 등록부를 읽고,
기존 Git 신원과 저장소 잠금·미완료 변경 복구·현재 선택 및 정책을 확인한 뒤 client 없이
커널을 시작한다. 등록부는 실행 권한이나 병렬 opt-in을 대신하지 않는다.
자세한 순서·장애 격리·기존 설치의 등록 방법은
[Gateway의 이슈 자동화 재시작](issue-automation-restart.md)을 따른다.

### Auto Delivery

IA6-2 ([#2560](https://github.com/RefinedStone/codex-exec-loop/issues/2560)) adds a separately
confirmed runtime Auto choice. Current provider metadata must identify the same private or internal
source repository; public, unknown, or missing repository identity caps Auto at Propose. Existing
lower levels keep their own policy behavior. Policy-required human gates, protected changes, budgets,
held work, and actor trust continue to apply.

Auto delivery uses the existing distributor and binds its permit to the exact reviewed source range,
current Merge gate revision, and source repository. It requires enforced task evidence and at least
one essential Command criterion with `git_diff_check_v1`; missing or unsupported criteria hold
delivery. The issue body does not automatically become confirmed typed completion criteria.

Automatic integration additionally requires process opt-in
`AKRA_PARALLEL_AUTONOMOUS_DELIVERY=1`. Without that opt-in, the current PR must have human approval
for the exact source SHA. Required checks, clean mergeability, and frozen base/head identity remain
mandatory in both cases. Auto cannot skip an unavailable or disabled PR workflow. See the
[Auto delivery contract](issue-auto-delivery.md) for authority and compatibility details.

Selecting Auto does not enable the global parallel pool or grant Spec approval. Binding-wide
pause uses the separate runtime contract below. Gateway startup restores confirmed Gated/Auto
repositories through the shared recovery path described in [Gateway restart](issue-automation-restart.md).

### Binding Pause / Resume

`set_issue_binding_paused` is a Runtime command for one registered issue binding. Acceptance closes
new action admission and persists a pending intent; an absent receipt is not Pause completion.
Completion follows work authorization fencing, permit revocation, and draining admitted requests
through their response or Unknown settlement. A started worker turn is not claimed to be forcibly
stopped. Existing execution facts, human answers, and task-level holds remain available.

Resume requires Native confirmation bound to the exact workspace, command, binding run revision,
binding metadata, autonomy revision, and current policy. A changed basis keeps the binding paused.
Old-generation callbacks and permits cannot acquire the resumed generation. Other bindings and
ordinary work continue, including delivery past a paused queue head. Native and TUI execution use
their repository owner's shared admission; pending commands and immutable completion outbox records
are recovered before reopening execution. See [Binding Pause / Resume](issue-binding-pause.md) for
accepted/completed states, execution boundaries, recovery, and the limits of remote Unknown results.

## Issue Automation Feedback

IA4-2 ([#2552](https://github.com/RefinedStone/codex-exec-loop/issues/2552)) is implemented
in prerelease through PR #2640 and its #2638 parent chain.
It adds GitHub status comments and the existing `akra:running` label. Assignee changes and provider
closing remain outside this slice.

Only user-policy `feedback.comment` and `feedback.labels` permit these writes; both default to
false. A repository policy cannot turn them on. The status body is a deterministic projection of
saved work state and execution/verification counts, passed through the shared-copy masking policy
and secret detector. It accepts no raw agent message. The publication count stays in local feedback
metadata so posting a status does not itself trigger another status update.

The private issue SQLite database stores immutable intentions before dispatch. Only the successful
`Recorded -> Sent` claimant may invoke one remote mutation. Recovery abandons an unsent recorded
intent and only reads a sent or uncertain intent; it never resends it. The single status-comment
owner is fixed by the full issue identity, stable actor ID, comment ID, intent marker, and body hash.
A lost create response can bind ownership only after a complete, unique readback. Conflicting
acknowledgements or ownership changes remain unresolved. An unresolved feedback intention blocks
new feedback and direct title/body publication for the same remote issue, including workspace
aliases; an unresolved title/body publication also blocks feedback.

Before the first execution grant, enabled label feedback confirms an owned start marker. An existing
foreign marker is not adopted, and a missing repository label is not created. Control, selection,
classification, or human-required label conflicts block use of the marker. Confirmed owned labels
are removed after done, cancellation, or failure when current policy still permits writing. Off,
held, stale, unknown, and pending-intervention states prevent new writes; readback of an already
sent intention remains available independently.

Collection and feedback share the existing repository-wide, process-shared publication lease from provider read through
observation commit. Only the exact confirmed label event is excluded from semantic observation.
An uncertain label mutation defers observation without changing its stored basis or flags; new execution
grants wait until readback settles it. A later event from the same account remains visible, and current policy is checked before exclusion,
so a policy change cannot hide a newly meaningful hold or selection label. Comment timestamps are
not triage inputs.

Confirmed actions atomically enqueue `issue_feedback_posted` with identity metadata and no body.
The issue detail query exposes the confirmed comment ID, publication-attempt count, and
`feedback_unconfirmed` reason. Attempts count each durable send claim once, including an uncertain
outcome; repeated reconciliation, confirmation, and event acknowledgement do not increase it.
The count is independent of the implementation-attempt budget. Wire generation and fake-provider
tests require no real GitHub write or model turn.

IA7-4 ([#2565](https://github.com/RefinedStone/codex-exec-loop/issues/2565)) adds an optional
GitHub Projects (v2) board column as a selection condition and, only when the user policy enables
`feedback.board_field`, writes the execution phase to one single-select board field through the same
feedback journal. A body-write approval never authorizes a board write. An unreadable board,
including a login without the `read:project` scope, is `board_unavailable` and not a mismatch.
See [GitHub Projects 보드 연동](issue-projects-board.md).

## Issue Decision Telegram Notifications

IA8-3 ([#2568](https://github.com/RefinedStone/codex-exec-loop/issues/2568)) lets the existing
`akra telegram` runner announce issue decisions and take answers. Notifications are off by default.
Only user-policy `feedback.telegram` turns them on; a repository policy can only turn them off.
The value is not part of the policy version, so enabling it does not supersede open decisions.

- **Source.** After each poll the runner reads the repository kernel record from a durable cursor.
  It announces `issue_decision_requested` (only while the request is still open),
  `issue_decision_arbiter_finished` with `applied` or `waiting`, and `issue_execution_progressed`
  with state `failed`. The first enabled cycle, and cycles while the policy is off, start from the
  end of the record; old events are not replayed.
- **Content.** Identifiers and closed enum names only: decision ID, provider, repository and issue
  IDs, gate, kind, option IDs, arbiter outcome, terminal class, and attempt count. No issue title,
  body, question text, local path, or provider error text.
- **Once.** Each notification has an intent key (`decision_requested:<id>`, and so on) stored per
  bot stream and chat in the repository authority store before sending. A send that fails, or a
  process that stops during a send, leaves the intent `unknown`. It is not sent again. Delivery is
  at most once, not exactly once.
- **Answer.** `/decide <decision_id> <option>` from an allowed chat (and, in groups, an allowed
  user) sends the kernel command `answer_issue_decision` with `caller: akra-telegram`. The runner
  replies `answered`, `superseded`, `already_resolved`, a rejection reason, or `failed`.
- **Evidence.** A Telegram answer carries no Desktop confirmation, so the kernel records it as
  `by: agent`. It cannot pass a `human` gate; the reply is `human_confirmation_required` (Q-IA11).

## Issue Comment Commands

IA8-2 ([#2567](https://github.com/RefinedStone/codex-exec-loop/issues/2567)) reads `/akra hold`,
`/akra release`, `/akra retriage`, and `/akra approve` from GitHub issue comments. Comments are
not read by default. The user policy must set `select.comment_commands = true`; a repository
policy can only turn it off. Only comments by a GitHub user account in the user-file
`select.trusted_actors` list are considered.

A comment is a command only when its whole body is one of the four commands. Other comment text is
not interpreted or stored. An edited comment is never a command, because another account may have
edited it; post a new comment instead. Each processed command is recorded once in the private issue
SQLite ledger by the issue's stable identity and the comment ID. The comment body is not stored.

A running agent can post comments with the user's `gh` login, so a user-account comment is not
human-confirmation evidence:

| Command | Result |
| --- | --- |
| `hold` | Applied at the next collection cycle through the existing hold intervention, before triage and start. It revokes work permits and records `issue_held`. |
| `release`, `retriage` | Recorded as a request only. They could reopen execution, so a person must issue them again from Desktop. |
| `approve` | Recorded only. It never answers a decision and never passes a `human` gate. |

The hold uses the deterministic intervention command ID `issue-comment:<comment ID>`. If the process
stops after the hold but before the comment record, the next cycle reuses that intervention receipt
without a second change. A removed trusted actor's later comments are ignored. Comments from
another, independent account are also not human evidence in this slice.

## Issue Integration and External Closure

IA4-3 ([#2553](https://github.com/RefinedStone/codex-exec-loop/issues/2553)) keeps trusted
integration and the current provider state separate. The detail query exposes the immutable
integration record and the latest observed external state (`open`, `closed`, or `unknown`).
An old confirmed close receipt never overrides a later reopen or an unavailable observation.

| Policy | Behavior |
| --- | --- |
| `close.when = "never"` (default) | Keep the issue open after integration. Enabled status feedback still reports completion. |
| `close.when = "integration"` | Require user-policy `feedback.transition = true`, trusted integration without a pending human recovery, and a separate verified human Close decision. |
| `close.when = "provider_link"` | Carry a canonical issue reference through the immutable work-order lineage and delivery queue. Add a closing keyword only when the actual target repository default branch equals the PR base/integration branch. |

A Close decision binds the work order, current shared-content and policy hashes, authorization
epoch, gate revision, integration record, source SHA, and integrated SHA. A Start approval grants
no closing permission. Before consuming a Close approval, the coordinator refreshes the external
issue and its assessment. Changed or unavailable content, held/stale state, and pending
interventions prevent the mutation. Declining or leaving the decision unanswered preserves `done`
and leaves the provider issue open.

Closing uses the existing feedback journal and publication lease: persist the immutable intent,
claim `Sent` once, issue one mutation, then read the provider. A lost response never triggers a
second close request. Confirmation requires a persisted, matching mutation acknowledgement and the
same issue/repository/account with exactly one new close event after the observed basis. Without the
acknowledgement, a same-account human close is indistinguishable from the lost mutation, so the intent
stays unconfirmed while the query still reports the observed provider state. Reopen or intervening
events remain unconfirmed. This confirms the accepted operation and observed result, not exclusive
causation in a concurrent provider session. A confirmed
close is not automatically repeated after a human reopens the issue.

`issue_integrated` and `issue_closed` are distinct durable records. Confirmed feedback and a
provider-observed Open-to-Closed transition are marked by different origins; an observation does
not claim to know who closed the issue. Ordinary tasks without an issue work order retain their
existing PR body. `provider_link` does not guarantee provider closure: the distributor's existing
integration/PR lifecycle is unchanged, and external closure remains an observed fact. The
`prerelease`-to-`main` promotion is outside this workflow.

## Desktop Issue Execution Tracking

IA4-4 ([#2554](https://github.com/RefinedStone/codex-exec-loop/issues/2554)) adds execution
tracking to the existing issue detail. The list continues to use the server's running, review, and
done groups. The detail exposes a saved execution projection, server-generated state/recovery
summaries, and the existing conversation, issue, and PR links.

The panel shows what needs an answer first (plan 56). The list starts with one status line: binding,
collection, autonomy level, and last collection. The collection mode and the autonomy choice are in the
"자동화 설정" tab; an Off list offers "수집 켜기" in place of "지금 동기화". A pause that is in effect, pending, or
uncertain is a strip above the list and above an open issue. The detail shows the title, the open decisions,
and the comment requests that can be applied, then the tabs "진행", "이슈 내용", and "판정". It opens on "진행" when
an execution is recorded or when only finished decisions exist. Finished decisions are closed rows in "진행" and
show the recorded answer when opened. Issue controls stay in a bar at the bottom; the less common ones and the
reasons for disabled ones are behind "작업 제어"
(`desktop/src/renderer/kernel/IssuePanel.tsx`, `desktop/src/renderer/kernel/IssueDetail.tsx`,
`desktop/src/renderer/kernel/IssueInterventions.tsx`).

Implementation attempts use the current effective policy limit; a failed policy read leaves the
limit unknown. Verification attempts and feedback publication attempts are separate counts. The
executor's revoked or completed execution limit is not used as the display budget. A missing
execution record is distinct from an unavailable or mismatched record. A review PR URL is retained
only from the validated work-order/task/active-validation lineage; the UI does not assemble a URL
from an issue number or substitute another task's PR.

Trusted integration, current external issue state, and feedback confirmation remain independent.
The detail can show integration complete with an open external issue, a contract-recovery reason,
or an unconfirmed publication at the same time. Recovery reasons and next-action summaries come
from the server, while available intervention commands remain the existing server actions.
Opening the conversation rechecks its exact stored target through the existing navigation path.
The refresh button of an open issue sends only the issue detail query: it does not wake collection, reconcile
execution, retry feedback, or start a model turn.

The recent timeline shows at most 20 real recorded events, newest first, for the full stable issue identity.
It merges retained storage with recent runtime records, deduplicates by sequence, and preserves
sequence order even if wall-clock timestamps move backwards. The query asks for one extra matching
record to report that older retained records exist. An unavailable event store is explicit; missing
history is not reconstructed from projection revisions. This view adds no generic history paging.
Execution, integration, closure, and feedback events schedule fresh queries, using the existing
workspace, connection-generation, selection, and stale-response fences.

## Issue Automation Flow Validation

The IA4-5 ([#2555](https://github.com/RefinedStone/codex-exec-loop/issues/2555)) regression harness
connects real collection, decision, coordinator, feedback, and execution services to on-disk SQLite,
slot worktrees, and a local bare Git remote. Source/provider responses, worker completion, and the
verified-human capability are supplied by fixtures. The original seven coupled-flow scenarios passed
in Linux; those results do not establish a completed live workflow.

Publication persistence uses platform-specific Unix and Windows leases. Windows uses its private
SQLite publication journal rather than the unsupported non-Unix PrivateRuntimeLease fallback.
The coupled suite now compiles on Unix and Windows, and its nine scenarios are registered in both
Windows native gates. The Windows fixture prepares and validates private owner ACLs; it initializes
planning through the real SQLite authority API rather than an unsupported direct filesystem fixture.
The [validation record](../validation/issue-automation-propose-flow.md) contains the Linux and
Windows regression results and the live macOS execution. The live run used Desktop native Start
approval and delivered [test PR #3520](https://github.com/RefinedStone/akra-desktop/pull/3520)
to the isolated test branch. The same [status comment](https://github.com/RefinedStone/akra-desktop/issues/2644#issuecomment-7611305722)
then showed the review state.

The scenarios reconstruct services against the same durable paths after registration failures or
lost acknowledgements. They check task identity across registration recovery, durable event receipts
after 10,001 synthetic events trigger production retention, and comment readback without resending
a lost create. They also cover current issue controls at slot and source-push boundaries. The run
found and fixed a registration-ACK-loss bug: execution observation now records the first recovered
`Submitted` fact in the same transaction as the task lineage, without backfilling existing lineage.
Service reconstruction does not simulate an OS process kill, and synthetic events do not start
model turns.

The [validation record](../validation/issue-automation-propose-flow.md) describes the exact real/fake
boundaries, test filters, and fields for observed results. Real model calls and test GitHub writes
remain unperformed. Live validation is planned on Linux with Desktop, Gateway, and the confirmation
helper sharing one user and `AKRA_HOME`, plus a GUI where the user can answer the real native
confirmation. WSLg GUI and GitHub/model authentication have not been checked. Separate user
permission and the product's native Start confirmation are required; the current
implementation-plus-planning path has no global one-turn guarantee.

## Parallel Contract

- Use supported Desktop or Admin parallel controls. `akra parallel-tick` performs a manual tick, not a UI toggle.
- The first off-to-on entry checks readiness, reconciles the guarded three-slot pool, opens an
  automation epoch, and dispatches accepted ready work up to idle capacity.
- Re-entering while enabled refreshes readiness and projection; it does not reset the pool or open
  a second epoch.
- Disabling automation invalidates late dispatch results but leaves worktrees for guarded recovery.
  Closing a client view does not disable parallel mode.
- If a worker completes after its automation epoch closes, the next pool reconciliation preserves
  the failed generation's branch and worktree under `.interrupted-<slot>-<key>` in the pool root.
  The old result remains available through `git worktree list`. The release of that slot lets the
  normal dispatch policy decide whether to assign the task again.
- If the epoch closes while the host applies an accepted official refresh, the result stays commit-ready and
  the next epoch delivers it.
- The same preservation applies when the Gateway process stops during a worker turn, but only when the
  recorded owner process and its worker processes are proven gone. The end of the owner is that proof
  on Windows. Linux needs a restart of the computer. On macOS, and after a Linux crash without a
  restart, the slot stays in use for a manual check.
- When the work order of a worker that waits for an answer is cancelled, no answer can come. The next pool
  reconciliation preserves its branch and worktree in the same way and releases the slot.
- Git does not move a worktree that has initialized submodules. Such an interrupted slot stays in use, and
  the pool board shows the steps that release it.
- Slot cleanup deletes ignored output. It keeps a Git repository in an ignored folder unless its files are
  committed and remote branches or tags have all of its commits. The delivery then waits, and its note
  names the folder. A clone with submodules is always kept.
- Pool, lease, task, session, and distributor mutations are serialized through application and
  durable cross-process gates. Client display state never decides capacity, retry, or dispatch policy.
- The application control-plane's bounded unsettled-cleanup ledger is the sole cleanup-notice
  authority; clients read the typed projection rather than maintaining a second ledger.
- When Akra cannot cancel the queued work of a closed automation epoch, the parallel status shows the
  oldest failed cleanup. Akra retries it, and the status shows when all cleanups are settled.
- Workers inherit the active app-server execution profile; the default is unattended
  `danger-full-access` with no approval prompts. They leave edits uncommitted, and a restrictive
  profile still declines approval requests in unattended connections.
  The host validates the exact lease, worktree, branch, frozen base, changed-file bounds, and final
  cleanliness before creating a source commit.
- Delivery is serial: source push, PR automation/review verification, exact reviewed-range
  integration into the configured branch, remote verification, and identity-checked cleanup.
- Remote, repository, visibility, integration branch, base OID, source SHA, and reviewed commit
  range are frozen before delivery. Drift blocks instead of falling back to mutable checkout state.
- Human review is required by default. Public-repository or autonomous delivery requires an exact
  parent-process opt-in; repository configuration cannot grant either permission.

### Work that Akra hands over

`hand_over_work` gives one chunk of work to the parallel mode of a repository (plan 65 C5, #4450). No
Desktop or Gateway host sends it yet; that is #4449.

- The input is `attempt_id`, `title`, `task`, `base_branch`, and an optional `start_commit_sha` (a full SHA).
  There is no model field: a worker uses the model of its parallel agent profile.
- One `attempt_id` is one task and one run. The kernel keeps it as the id of a work order. The same id
  returns the same task, also after a lost reply or a restart of the Gateway or the kernel. The first
  input stays. To try again, send a new `attempt_id`.
  A task that the `remediate` mode of the PR validation adds to the same work order does not run.
- `base_branch` must be the integration branch of the repository. Another branch is rejected with
  `base_branch_mismatch` and nothing is stored. The command needs a running kernel; without one it is
  rejected with `kernel_unreachable`.
- The work starts without another approval, but only while parallel mode is on and a slot is free.
- `seen_projects` holds the projects that the writers of the task saw, and the projects whose name or folder is in the
  text of a lent piece: the next attempt then hides a locked name. The kernel reads their locks before it
  takes a slot and again before the first turn. When one of them is locked or forgotten, or when the locks
  cannot be read, the attempt ends as `failed` with `project_locked` and nothing is sent; Akra then prepares a
  new attempt. Work that already started is not stopped.
- `granted_projects` holds the projects that can stay locked: the ones that the user allowed for this one time, and the
  project of this repository when the task has its text. A project that the user forgot after that also ends the attempt.
- The worker starts on a new `akra-agent/...` branch: at `start_commit_sha`, or at the tip of the integration
  branch. A start commit that cannot be used ends the attempt. It never falls back to another commit.
- The delivery pushes the branch and opens a new pull request. It does not merge that pull request, also not
  with `AKRA_PARALLEL_AUTONOMOUS_DELIVERY=1`, because this work order has no `integrate` permit.
  The kernel does not use the slot after that, so the next tick returns it to idle and the next work starts
  while the pull request is still open. The delivery row shows `permit_missing: integrate` until then, and
  `done` after it. The local `akra-agent/...` branch stays. The slot stays in use when the kernel cannot read
  that the head of the pull request is the delivered commit, or when the slot has changes that are not in a
  commit. The kernel tries again in each 5-minute window. Files that Git ignores are an exception: the return
  deletes them, as it does for a slot whose work is merged.
- Just before parallel mode opens any pull request, it reads the locks and hides the name, the aliases, and the folder of
  each locked project in the title and the body, with the rules of the search answers. This includes a title that a
  person wrote. The name of this repository, the branch name, the task ID, and the issue address stay. An open pull
  request keeps its title. When the locks cannot be read, no pull request opens: the delivery row shows the reason, and
  the kernel tries again with longer waits, at most eight times. Not hidden: a title that a bot wrote after it saw a
  locked project and that does not say the name, the name of a forgotten project, and the commit messages and the code
  that Codex writes.
- Only the worker of this work reads the request, because the request can contain text from another project.
  Auto-follow in the main conversation uses the next task that is not handed work, also after an attempt that
  failed. The planning worker does not see this work in its prompt or in `akra planning-tool`. When the work
  ends, the kernel records `done` itself: it does not call the planning worker, so the answer creates no new
  task. If a person added an essential criterion to this work, the task stays open for that person.
  If the kernel cannot read which tasks are handed work, neither of them gets a task at that time.
- `handed_work` answers from the stored records: `not_known`, `waiting`, `running`, `pull` (number and head
  commit), or `failed` with a reason. `pull` is the state when the pull request opened; it does not say
  whether the pull request is merged or closed later. The caller reads that from GitHub. A blocked delivery
  that the kernel tries again by itself is `running`. An attempt that failed does not run again. A missing
  `work` means that the records cannot be read.
- A kernel that stops during a run ends the attempt as `run_interrupted` when the next pool reconciliation
  releases the slot. Where the end of the worker processes cannot be proven (see the macOS and Linux rule
  above), the slot stays in use and the answer stays `running`.

The local Admin graphic dashboard keeps those facts passive, but its harness controls are real
application commands. CSRF-protected browser actions can enable the automation epoch, request the
next accepted task, refresh the supervisor projection, or disable the loop through one persistent
`ParallelModeControlPlaneHandle`. The HTTP adapter drains typed background completions back into
that handle before reporting control state; it does not call Git, GitHub, pool, or distributor
adapters directly.

Post-merge PR validation is a durable application scheduler, not an Admin or TUI refresh loop. An
unset repository-local `akra.prValidationMode` defaults to `observe`: provider evidence and exact
Actions target SHAs are recorded, but automatic Queue admission is blocked. `remediate` admits only
typed actionable findings through the ordinary Planning Queue and worker lease/worktree lifecycle;
`off` stops new polling without deleting history. The Admin Validation Rail distinguishes
Integrated, Verifying, RemediationQueued, RemediationRunning, Verified, Blocked, and Failed, and its
rollout banner states the effective mode, Queue admission policy, and separate Ruleset approval
boundary. See [PR Validation Rollout](pr-validation-rollout.md).

Rollout timing evidence follows a separate read path. The application query service validates the
collector schema, repository/base identity, generated time, evidence SHA, and 48-hour freshness
boundary before projecting actual and historical Fast Gate distributions, CI/Post-Merge timing,
sample scope, quota, and typed warnings. The repository authority retains at most 64 redacted
snapshots and exact collection lease/CAS state. Dashboard bootstrap contains only the latest
summary; the evidence drawer lazily requests at most 20 stable, cursor-ordered history rows. SSE
contains only evidence revision invalidation. A durable replay recalculates freshness, and a source
or store outage degrades to the last valid read-only projection without stopping the parallel
control plane.

The `/admin/akra` game projection uses a PixiJS 8 world over the same dashboard snapshot. Its
validated frontend store, semantic camera zoom, worker movement, furniture occlusion, and scene
selection remain presentation-only; see [Admin Game Frontend](admin-game-frontend.md).

For UI/UX debugging, `akra admin --debug-harness` starts an application-owned, non-durable Fake
scenario clock behind the same dashboard contract. It supports normal delivery, blocked recovery,
queue pressure, and the ten PR-validation recovery scenarios without mutating real planning,
parallel, Git, or GitHub authority.

### Claude workers

A parallel agent profile with `"engine": "claude"` runs its new worker turns with the unmodified `claude` CLI
from `PATH`. All other profiles stay on Codex; for conversations see [Claude conversations](#claude-conversations). It needs a native install of
Claude Code 2.1.259 or later; the npm `claude.cmd` shim on Windows is not supported.

- One process runs one turn: `claude -p --output-format stream-json`, with the prompt on stdin. The thread id is
  `claude-<session id>`; a user answer resumes that exact session (`--resume`), whatever the profile says later.
- `claude` owns the login. Akra does not read its credentials and does not forward `ANTHROPIC_API_KEY` while the
  process environment is scrubbed. `CLAUDE_CONFIG_DIR` is forwarded; the OpenAI keys never are.
- The worker gets the active `AKRA_HOME` and the installed `akra` on `PATH`, as a Codex turn does.
- The worker uses the Codex worker policy. The full-access default is `bypassPermissions`. `workspace-write` is
  `acceptEdits` with the Claude sandbox required. `read-only` gives only the read tools. A call that needs an
  approval is denied; nobody is asked.
- Project and local Claude settings and all external MCP servers are off for the worker. User settings and user
  hooks apply only with full access; the two narrower policies ignore them (`--restricted`). The worker is told to
  read `AGENTS.md` and `CLAUDE.md`.
- Background commands and background subagents are off, so a turn cannot end before its work ends.
- A turn completes only when the last result reports success and the process exits with 0. A stop request sends
  SIGTERM, so Claude ends its own shell commands, and kills the process tree after 5 seconds.
- `AKRA_PLANNING_WORKER_ENGINE=claude` also runs the hidden planning workers with this CLI. The default is `codex`;
  an unknown value gives a warning and uses `codex`. The contract and the parent identity are the same as on Codex. The
  skill text is in the program: Claude gets it before the prompt, and Codex gets it as a file that Akra writes to
  `$AKRA_HOME/planning-skills`. The session is not saved, and a superseded request stops the process. The model
  is the default of the `claude` user.
- Not available: steering a running Claude worker, and the prompt log. Desktop cannot open a Claude worker thread.
- Tests use a fake `claude`. No run with the real CLI and an account has been recorded.

### Claude conversations

Desktop can hold a conversation with the same `claude` CLI on this computer. Codex conversations do not change.

- Off by default. On a computer with Claude Code conversations (the folder `projects` in its configuration folder), the
  sidebar shows one line, "Claude Code 대화도 보기". It says what changes and turns the section "Claude Code" on. The line
  does not come back after the user closes it or has turned the section on once; the switch "Claude Code 대화" in the
  Desktop settings stays. Desktop does not connect to the host before that, and nothing reads the conversations. The
  Dots switch does not show the section.
- The Gateway decides at startup if it adds the host `claude` (`/host/claude`). `AKRA_CLAUDE_HOST` = `0`/`false` leaves it
  out. `1`/`true` or the file `$AKRA_HOME/claude-host/enabled` adds it also without conversations.
- A new conversation runs in the folder of the screen that is open; Desktop asks for a folder when there is none. The
  folder does not change later. The line above the conversation shows it, and its permission button tells what Claude
  may do without a question.
- One process runs one turn, as for the workers. The first turn makes the session and each later turn resumes it.
  Answers stream. Shell commands, file edits, and other tools show as steps of the turn. An open step also shows what
  Claude told a sub-agent, a message, a monitor, or a skill.
- When a turn ends, the steps and the text that Claude wrote before a tool fold into "작업 과정", as for Codex, and the
  answers stay. "복사" copies only the answers. The host reads which is which from the `stop_reason` of the message; a turn
  that an older host stored has no such mark and stays open.
- The sidebar list "상태" groups the Claude conversations with the Codex ones: 내 차례, 읽을 것, 작업 중, and 나머지. The
  section of Claude Code then keeps only its line with the connection, the reload, and the new conversation. The chosen
  list ("프로젝트" or "상태") stays after a restart of the app.
- A right click on a conversation in the sidebar can pin it to the top of the section, mark it as unread, open its folder,
  and copy the folder path or the id that `claude --resume` takes. The Claude host has no request to rename or
  archive a conversation, so those two are not there. Pins stay on this computer.
- The one-line recap that Claude Code writes while the user is away from the terminal shows under the answer, as "요약", until the
  conversation goes on. The "이어서 하기" list of the new-thread screen shows it too, as it was when Desktop read the list. The
  place where Claude compacted the conversation shows as "문맥 압축".
- What the user sent in the terminal while Claude worked shows in that turn, at the place where Claude got it. Reports of other
  agents and of background tasks, which Claude Code records in the same way, do not show as the words of the user.
- The "문서" panel of a Claude conversation lists the pull requests that Claude Code recorded in it, the latest first. Desktop reads
  them again when a turn ends and on "새로 고침". It does not look for other external documents there.
- Desktop reads every 5 seconds which conversations are open in a Claude Code of a terminal, and marks them in the list and in
  "이어서 하기": working, waiting for a permission, or waiting for an answer. An open one says above the input that the terminal has
  it, before the user writes: only the terminal can answer, and Desktop can send only after that Claude Code ends. When a turn in
  a terminal ends, or a new conversation starts there, Desktop reads the list again. When a terminal waits one minute for a
  permission, for an answer, or after a turn of at least one minute, an OS notification says so once; a click opens the
  conversation in Desktop. That finished turn is also marked unread, so a person who missed the notification finds it in "읽을 것". The
  mark goes when the user opens the conversation, writes in that terminal (Claude Code records the time as `promptedAt`), or
  closes it. A Claude that ended its answer and has only background commands left counts as working for 15 minutes, because it mostly goes on
  when they end. After that it waits for the person, as after a turn: a development server can run for days. An answer that the person
  opened here meanwhile is not told. While Claude works in a terminal,
  the commit graph runs no operation in the worktree of its folder, and Desktop neither returns it to the base branch nor puts fetched
  commits in it, as for the turns of Desktop. Desktop keeps what it last saw of each terminal, so at the next start it marks the long turns that ended in an open terminal
  meanwhile, without a notification, and removes the mark of a conversation that the user answered there. The conversation on the screen follows its
  terminal: when its record changes, Desktop reads the last two turns and puts them behind the known ones. A turn that runs there
  is drawn as running, and Desktop cannot stop it. A Claude that is not in a terminal (`claude -p`, an editor) is not followed:
  choosing the open conversation again reads its new turns. After each read Desktop waits 10 times as long as the read took, and at least
  5 seconds. The host reads a record from its start once and then only the lines that Claude Code added, because the record of a
  conversation of several days can be hundreds of MB. It starts again when the user rewinds the conversation or the file is replaced.
- What Claude asked in the terminal (`AskUserQuestion`) and the chosen answers are a card outside the folded work. The
  card takes no answer.
- File edits in the folder run without a question. Shell commands run without a question in the Claude sandbox, which
  can write only in the folder and has no network. Where Claude cannot turn on its sandbox (native Windows, checked with
  2.1.358), a turn does not start and the conversation says so. "터미널에서 이어 가기" under that turn puts its text back in
  the input and opens the conversation in the terminal; "쓰던 글을 터미널로" then takes the text there.
- When this app opened that terminal, "터미널 보기" shows its tab, and closing the tab during a turn of Claude asks first.
- While a terminal holds the conversation, "쓰던 글을 터미널로" above the input puts the draft in the input of the Claude Code that this
  app opened. The user presses Enter there. A question or a menu in the terminal gets no words. For another terminal the draft goes to
  the clipboard and stays in the input until "여기서 지우기" on that notice. The notice says so when images stay behind.
- "터미널에서 이어 가기" opens a new terminal in the app, in the folder of the conversation, and runs `claude --resume` there.
  A conversation without a session file starts with `claude --session-id` and its own id, so what the user does in the terminal comes
  to the same conversation, and Desktop can go on with it later. The terminal follows the settings of
  Claude Code, not the limits above. It does not open during a turn, when the folder is gone, or when another Claude
  Code has the conversation open.
- When Claude wants to run a command outside the sandbox or change a protected file, the conversation shows the same
  approval card as for Codex, in every window that has it open. "이 세션 동안 허용" holds for the same command in the
  same folder, or for the same file, in that conversation until the Gateway stops.
- A request without an answer waits, also while Desktop is closed. It is denied after 24 hours. An interrupt or the end
  of the turn withdraws it. Workers have no cards: their requests are denied at once.
- Claude asks through a `PermissionRequest` hook. The hook starts the executable that holds the Gateway with
  `claude-permission-request`. The request and the answer are files in `$AKRA_HOME/claude-host/approvals/`. Claude and
  its sandboxed commands cannot write in `claude-host`. A command that the user let out of the sandbox has the full
  access of the user.
- The host answers `initialize`, `model/list`, `thread/list`, `thread/read`, `thread/turns/list`,
  `thread/items/list`, `thread/start`, `thread/resume`, `thread/unsubscribe`, `turn/start`, `turn/interrupt`, and
  `thread/stop`. Other requests get `-32601`. It refuses an unknown model or effort, any policy, and input
  that is not text or an image.
- The host keeps the text of its own turns in `$AKRA_HOME/claude-host/store.jsonl`. Tool output is cut at 65,536
  characters there. When Claude has deleted its session, the next turn fails and that text stays readable.
- Conversations from a terminal or another Claude client are in the same list: the 100 that changed last, with the
  title and the folder. The host reads them from the session files of Claude (`~/.claude/projects`, or
  `CLAUDE_CONFIG_DIR`), never writes there, and does not copy their text. The format is not official, so an unknown
  line is skipped. Sessions that `claude -p` started, such as Akra workers, are not in the list.
- A turn from Desktop continues such a conversation in its own folder. Turns that other Claude clients send later show
  in the same conversation. Completed turns that the user rewound in a terminal are not shown. A turn is refused while
  another Claude Code has the conversation open.
- Desktop reads the list when it connects. The reload button of the section adds new conversations. An open
  conversation follows a terminal only in steps of 5 seconds, not word by word.
- A turn goes on when Desktop closes. The Gateway stops running turns when it stops. A turn that a dead Gateway left
  open is `failed` after the restart.
- Claude can suggest the next input. This is off by default because Claude can send one more request on the account of
  the user for each turn. The Gateway turns it on at startup when `AKRA_CLAUDE_PROMPT_SUGGESTIONS` is `1`/`true` or
  the file `$AKRA_HOME/claude-host/prompt-suggestions` exists. The host then adds `--prompt-suggestions` to each turn.
  A `claude` without that option (checked: 2.1.358 has it) fails the turn.
- The suggestion shows in the empty input, as for Codex conversations: Tab or the button puts it in the draft, and
  nothing is sent. It is not stored. Claude does not make one for each turn. Akra never generates its own suggestion
  for a Claude conversation. The host waits for it at most 5 seconds after the answer, and the turn stays open for
  that time. The end of the Claude process can then take 5 more seconds.
- The change panel, the commit graph, a new terminal, and the title in the top bar use the folder of the Claude
  conversation on the screen. On the new-thread screen the graph and a new terminal use the chosen folder. A running turn
  of Codex or Claude in the same worktree blocks the Git operations of the graph.
- The Akra, issue, work, and skills panels, a new thread, and a browser conversation also use that folder, so Desktop attaches to
  the kernel of that repository. The delegation and tunnel panels stay with the last Codex conversation.
- The Akra screen shows that folder beside its name and can change it, as the new-thread screen does. A new work is
  written for the GitHub repository of the folder. Without one, Akra does not take the work.
- Selected text of an answer, selected terminal output, selected lines of the change panel ("초안에 넣기"), and the
  prompt of a stopped turn go into the draft. Nothing is sent.
- Claude cannot take more text while it works. The send button and Enter then add the text to the list for the next turn
  above the input, as with Codex. Each entry can be changed, moved, and deleted. The first entry goes as a new turn when
  the turn completes; a failed or stopped turn pauses the list. The list is only in the memory of the window, and
  closing the window asks first. If you turn Claude off, text and images that were not sent go back
  to the draft.
- PNG, JPEG, WebP, and GIF images go to Claude with the text (paste, drop, or the image button; at most 4). Images that a
  person sent from a terminal are also on the screen. The host keeps the images of its own turns in its store.
- The model and the effort of the next turn are beside the input, as with Codex. Without a choice, a turn uses the values
  that the user saved in the terminal with `/model` and `/effort` (`model` and `modelSettings` in the `settings.json` of
  Claude Code). A choice holds for that conversation only. The first model, "… · 터미널 설정", removes the choice: the
  conversation follows the terminal again. The host gives only these two settings to each turn, because its limits keep
  Claude from reading the user settings.
- `@` finds a file in the folder of the Claude conversation, and a dropped file becomes its path in the text, as with
  Codex. The local Codex app-server does the search.
- The sidebar marks a Claude conversation like a Codex one: working, waiting for an approval, failed, not read. An OS
  notification tells of an approval, a failure, and the end of a turn; a click opens the conversation. A working
  Claude turn also keeps the computer awake when that setting is on.
- "Claude로 대화" on the new-thread screen makes a conversation in the chosen folder and moves the draft and its pictures to it.
  Nothing is sent. An isolated space is only for Codex threads, so the button waits for "기존 폴더". The palette and "+" in the
  sidebar start in the folder on the screen.
- The command palette and the "이어서 하기" list of the new-thread screen show Claude conversations with the Codex ones. The
  folder name then ends with "· Claude". The palette also says how long ago each conversation changed. It finds them by title, folder, and the word "claude",
  and by what the user and Claude said: the host answers `thread/search` from the session files of the listed conversations. It
  does not search commands, their output, or files. The host runs one search at a time; a newer search of the same window
  replaces the older one.
- The steps of a turn say what Claude did. A command shows the short description that Claude gave it; open the row to
  read the command. A read, a search, and a sub-task show the file, the pattern, or the description, not only the tool
  name. An image file that Claude read is a viewed image, and the opened row shows it from the disk. A read that failed
  keeps its error. An approval card always shows the command.
- Not available: steering, forks, the Akra review of the PR, and the cleanup offer after a merge.
- Tests use a fake `claude`, as above.

## Gateway Daemon

`akra-gateway` is a resident daemon that relays local clients (Akra Desktop and the kernel CLI) to a
Gateway-owned `codex app-server`. It is P1 of [the Akra Desktop plan](../plan/17-akra-desktop/README.md).
Akra Desktop (`desktop/`) runs from source as a development build; it has no packaged release yet.

- Endpoint: unix `$AKRA_HOME/run/gateway.sock` (directory `0700`, socket `0600`); Windows named pipe
  `\\.\pipe\akra-gateway-<user SID>-<authority profile ID>` with an owner-only security descriptor,
  first-instance creation, and remote clients rejected. The suffix is the existing 64-character provider
  authority profile ID, including for the default profile. Different homes use separate pipes; existing
  case aliases and supported ancestor-junction aliases retain the same identity. Credential names and
  profile path validation are unchanged. No TCP port is opened. Startup prints
  `akra-gateway listening on <endpoint>`.
- `akra-gateway --print-endpoint` prints exactly one endpoint line and exits. It accepts no additional
  arguments and resolves the profile before diagnostics, recordings, directories, locks, key stores,
  upstream processes, or listeners are initialized.
- On Windows, Desktop asks its selected Gateway executable for this endpoint and keeps that executable,
  environment, and working directory together for ordinary connections, delegated chats, confirmations,
  and daemon startup. A failed, timed-out, legacy, or malformed helper response prevents connection.
  Browser, Vault, and other native helpers also reuse the selected absolute executable; helpers that
  operate on a workspace keep that workspace as their cwd. Unix socket resolution and the explicit
  Desktop `AKRA_GATEWAY_ENDPOINT` override retain their existing behavior.
- Upgrade Windows Desktop and Gateway together. Finish active work before stopping an older Gateway:
  use Ctrl+C in the terminal that launched it, or identify the background `akra-gateway.exe` process by
  its executable path and PID in Windows Task Manager and end that process. Closing Desktop alone may
  leave the daemon running. Then start the updated Desktop with the intended `AKRA_HOME`; an old daemon
  retaining that profile's lock must finish first. Clients never fall back to the old SID-only pipe and
  do not terminate an existing Gateway automatically.
- Upstream: the Gateway runs `codex app-server --listen unix://$AKRA_HOME/run/codex-app-server.sock`
  with the pinned executable, `-c` security overrides, and scrubbed environment. When it finds no Codex, it
  looks again with the same backoff; the search uses the `PATH` that the Gateway started with. When an
  upgrade removes the pinned files, the next Codex start (upstream, session, or kernel) searches again. It
  restarts an exited upstream with 1 s to 30 s backoff and reports the count in `akra/gateway/info`.
  It records the upstream pid in `$AKRA_HOME/run/gateway-upstream.pid`; on unix a new Gateway stops an
  upstream that a crashed Gateway left behind (only when that process is still an `app-server` for the
  same socket) before it starts its own.
- Sessions: each client WebSocket gets its own `codex app-server proxy --sock …` child, so `initialize`,
  request ids, and thread subscriptions stay per connection. Frames pass through unchanged; only
  `akra/*` requests are answered by the Gateway (`akra/mcp/*` is the MCP hub, `akra/context/*` is the
  work context, and `akra/project/*` is the project context, see below;
  `akra/gateway/info` returns gateway and codex versions,
  start time, and upstream restarts). An upstream restart closes clients with WebSocket close `1012`;
  an unavailable upstream closes them with `1013`.
- Hosts (plan 25 S1a): a connection selects its upstream host with the WebSocket request path
  `/host/<id>`; any other path means `local`. Production registers `local`, the app-server above, and
  `cloud` only when `AKRA_DOTS_CLOUD` is `1`/`true` or the flag file `$AKRA_HOME/dots/cloud-enabled`
  exists; the Gateway reads this once at startup. Desktop's command "Dots 켜기 / 끄기" writes or
  removes that flag (`desktop/src/main/dotsSettings.ts`) and turns the sidebar's remote section on or
  off with it, so the user enables dots in one step. At startup Desktop also turns the section on when
  the flag exists and the user never chose a value for the section. The cloud host appears on the next Gateway start,
  without dropping local sessions.
  An unknown id is closed with `1008`. `akra/gateway/info` also returns `host` (the host of this
  connection) and `hosts` (id, codex version, start time, and restarts of each host). On a connection
  to a host other than `local`, `akra/kernel/*` is refused with `-32601`, `akra/context/*` answers
  with empty `resources` and does not read or write the ledger, `akra/mcp/*` is unchanged, and
  `AKRA_GATEWAY_RECORD` records nothing.
- Commit graph (plan 27 G1, G2): `akra/git/graph` with params `{ cwd, limit?, cursor? }` returns one page of
  the commit graph of the repository that contains `cwd`: `repository`, `stale`, `head`, `refs` (local
  branches, remote branches, and tags; first page only), `rows`, and `next`. A row carries the commit
  (`id`, `parents`, `authorName`, `authorTime`, `subject`) and its lane placement (`lane`, `lanesIn`,
  `lanesOut`, `lanesThrough`). The Gateway reads with `git for-each-ref` and
  `git log --date-order --branches --remotes --tags HEAD` through the hardened Git boundary and writes
  nothing. `limit` defaults to 300 and is capped at 1000. The Gateway keeps no state between pages: the
  client returns `next` as `cursor`, and a cursor from before a ref change answers `stale: true` with no
  rows. A cursor with more than 4,096 lanes is refused. A folder outside a repository answers
  `repository: false`. The methods exist only on `local`
  connections.
  Since plan 27 G2 a page also carries `refsDigest` (a digest of HEAD, the refs, and the worktrees) and,
  on the first page, `worktrees` (`path`, `head`, `branch` from `git worktree list`). `refs` includes
  backup refs (`refs/akra/backup/*`, kind `backup`), the log includes the commits they reach, and a row
  reached only from a backup ref has `backupOnly: true`. The inner commits of a stash (its second and third parents) have no row and no lane. Akra writes the backup refs before an operation that can drop commits.
  `akra/git/refs` with `{ cwd }` returns `{ repository, refsDigest }` without reading commits. Since #2851
  it also returns `operationInProgress` (`merge`, `rebase`, `cherry-pick`, `revert`, or `bisect` in this
  worktree, from the marker files in its git folder, else `null`) and `conflictedFiles` (paths with
  unmerged index entries, `git ls-files --unmerged`). Neither reads worktree files, and neither is part
  of the digest.
  `akra/git/commit` with `{ cwd, commit }` returns `{ commit }`: the full message, author, committer,
  parents, and the diff against the first parent (`git show --first-parent --no-ext-diff --no-textconv`),
  or `commit: null` for an unknown sha. `commit` must be a full sha (40 or 64 hexadecimal characters). A diff over
  2 MiB is not read; the answer has `diffTooLarge: true` and an empty `diff`.
  Since plan 27 G3 the Gateway also changes a repository, only through the operation engine
  (`crates/services/src/application/service/git_operation.rs`). The operations are `reset` (move the checked-out
  branch and its worktree to a commit), `move_branch` (move a branch that no worktree has checked
  out), `checkout_branch`, and `checkout_commit` (detached). `akra/git/plan` with `{ cwd, operation }`
  returns a plan and changes nothing: `expectation` (the HEAD position and, for `move_branch` and
  `checkout_branch`, the commit of that branch), `before`, `after`, `impact` (`dropped`, `unreachable`, `gained` commits of a
  branch move), and `blockers`. `akra/git/execute` with `{ cwd, operation, expectation }` builds the
  plan again and runs it only when the expectation is equal and there is no blocker; otherwise it
  answers `{ status: "stale", plan }`. A run answers `done` or `failed` with the journal record.
  `akra/git/operations` returns the 50 newest records and `akra/git/undo` with `{ cwd, opId }` runs the
  inverse operation when the repository is still in the state that operation left, and answers
  `refused` otherwise. A `reset` or a checkout is undone only from the worktree that ran it; a
  `move_branch` from any worktree. Blockers: no repository or commit, an unfinished merge, rebase,
  cherry-pick, revert or bisect in this worktree, an unknown commit or branch, a detached HEAD or
  uncommitted tracked changes (for `reset`), a branch that a worktree has checked out or that an
  unfinished rebase or bisect of any worktree uses, a branch named `akra-agent/…`, a `.gitattributes`
  or `info/attributes` that sets a `filter`, and a repository Git setting that runs a program (a
  filter, `core.worktree`, `diff.external`, …; the check of `git_execution_guard`). Before a branch
  moves, the engine writes `refs/akra/backup/<branch>/<op-id>` at the old
  commit; after it, the engine deletes the backups of that kind that are both older than 30 days and
  beyond the newest 20 of their branch. The commands are `git update-ref`, `git reset --keep`, and
  `git switch`, with `submodule.recurse=false`. The Gateway's Git reads only the repository
  configuration; the commands also receive `core.autocrlf` and `core.eol` from the user and system
  configuration (repository, then user, then system), and no other user setting. The journal is
  `git-operations.jsonl` in the repository runtime directory under `AKRA_HOME` (newest 2,000 lines).
  The engine does not know about running turns.
- Cloud host (D-19): `/host/cloud` bridges to the OpenAI cloud app-server with the access token of
  `~/.codex/auth.json`. The bridge forwards only the public-protocol methods it allows
  (`initialize`, `initialized`, `thread/list`, `thread/read`, `thread/turns/list`,
  `thread/items/list`, `model/list` for reading, and `thread/resume`, `thread/unsubscribe`,
  `turn/start`, `turn/steer`, `turn/interrupt`, `thread/stop` for a conversation), plus error and
  result responses. It answers every other request with `-32601` and drops other notifications and
  binary frames. It never hand-writes a private method such as `turn/addUserMessage`. The bridge
  allows those write methods, but Desktop has no control that sends them: cloud threads are read-only
  in the UI. When the
  cloud rejects the login (HTTP 401 or 403) the connection closes with `1008` and reason
  `cloud login rejected`. The bridge pings the cloud every 10 seconds and ends the session after 60
  seconds of silence (`crates/outbound/src/adapter/outbound/app_server/cloud_upstream.rs`).
- ChatGPT PoC host (plan 37 A1, temporary): `/host/chatgpt-poc` is an app-server stand-in with no
  child process. It is off by default. The Gateway registers it at startup only when
  `AKRA_CHATGPT_SHIM` is `1`/`true` or the flag file `$AKRA_HOME/chatgpt-shim/enabled` exists. It
  keeps its own thread, turn, and item records in `$AKRA_HOME/chatgpt-shim/store.jsonl` (the D-05
  exception, Q-37-1). It answers `initialize`, `thread/list`, `thread/read`, `thread/turns/list`,
  `thread/items/list`, `thread/resume`, `thread/unsubscribe`, `thread/start`, `turn/start`,
  `turn/interrupt`, `thread/stop`, and a fixed one-entry `model/list`. Every other request gets
  `-32601`. `turn/start` (B1) takes text and at most 10 base64 images (png, jpeg, webp, gif), one running turn per thread. It stores the
  `userMessage`, emits `turn/started`, and sends the text through the delegated chat driver of the
  local host connection (plan 29 reverse RPC, port `ChatPageDriverPort`, no delegation callback). The
  turn id is the driver request id: the shim sends it at most once, observes an unconfirmed send
  without sending again, and after a Gateway restart observes its unfinished turns with the same id.
  A thread keeps its ChatGPT conversation URL; the next turn continues it only when the page account
  matches the `~/.codex/auth.json` account. On completion the shim reads the conversation record once
  (`ChatsPort::read_chat_record`) and stores the last assistant text as `agentMessage`
  (`akraAnswerSource: "conversationRecord"`). If that read fails, 429 included, it stores the page's
  DOM answer with `akraAnswerSource: "dom"` and `akraRecordError`. When `AKRA_CHATS_CODEX_HOME` is
  set, ChatGPT chat reads (`ChatsPort`) and the account check use `$AKRA_CHATS_CODEX_HOME/auth.json` instead of the
  `CODEX_HOME` one; the local app-server does not receive this variable. No local connection, an account
  mismatch, page failures, limits, and the 60-minute deadline end the turn `failed` with the reason;
  `turn/interrupt` and `thread/stop` send the driver `stop` and end it `interrupted`.
  The thread status is `active` while a turn runs and `systemError` after a failed turn; the shim emits
  `thread/status/changed` at the start and the end of each turn.
  Inputs are validated against the bundled v2 UserInput schema before storage (64 MiB JSON limit).
  Resume honors `excludeTurns`; turn and item pages have stable ID cursors, at most 100 records,
  and a 128 MiB payload budget. Oversized full-history reads are rejected rather than closing the connection.
  Tool hosts (plan 38): `toolHost/list` lists the hosts of `$AKRA_HOME/chatgpt-shim/tools.json`. When that
  file is missing, it lists the account's Akra Tunnel connectors instead (S7). The Gateway reads the
  connected connectors (`POST /backend-api/aip/connectors/links/list_accessible`), keeps the personal
  (`INDIVIDUAL`) MCP ones, and keeps those whose `GET /backend-api/aip/connectors/{id}` has a `tunnel_id`.
  Each one is a `remote` host whose id and label are the connector name. Connectors that share a name
  are left out. There is no default host. The read runs in the background and again at most every 5
  minutes (30 seconds after a failure). A connector that fails to read keeps its last entry, and the next read comes 30 seconds later. The last
  list is saved in `$AKRA_HOME/chatgpt-shim/discovered-tools.json` and is the starting list after a
  restart; without it, the Gateway start waits up to 3 seconds for the first read. A `tools.json` that
  exists, valid or not, replaces this list (`crates/outbound/src/adapter/outbound/app_server/cloud_connectors.rs`).
  Desktop treats it like any other remote host: read-only, and shown only while the remote section
  is on. Writes from Desktop come with A2. Only `src/composition/chatgpt_shim.rs`
  imports the module (`crates/outbound/src/adapter/outbound/chatgpt_shim.rs`, boundary test
  `only_composition_imports_the_chatgpt_shim_host`).
  See [Web Runtime ownership](web-runtime-ownership.md) for lifecycle boundaries and regression checks.
- Dot list (D-19): while the cloud host is enabled, `akra/dots/list` answers `{ dots }` with the id,
  display name, status, kind, paused flag, and current work thread of each cloud agent. The Gateway
  reads them with `GET https://chatgpt.com/backend-api/tbo` through `curl -q --config -`, so the token
  stays out of argv, disk, and logs; it reads the first page only. When the cloud host is off the
  method is unknown (`-32601`). Desktop asks once per remote connection. Above the local folders,
  "Dots" holds the dots and, folded under "작업 대화",
  the work threads that an agent made (`threadSource` starts with `aeon`); "클라우드 · 읽기 전용" holds
  the cloud threads that the user made (`crates/outbound/src/adapter/outbound/app_server/cloud_dots.rs`,
  `src/adapter/inbound/gateway/dots.rs`).
- The same cloud setting enables read-only access to personal ChatGPT history on remote connections.
  The main window requests `akra/chats/list` once for its remote session. Reconnecting or opening a
  dot window does not reload this list. Disconnecting clears the displayed titles and conversation
  because the next connection may use a different account. The "ChatGPT" section lets the user
  refresh the list manually.
  Selecting a chat calls `akra/chats/read` and displays text from the active conversation branch.
  During an account rate limit, a cached list or conversation carries `limited: true` and the
  optional `retryAfterSeconds`. Desktop identifies this as the last successful read. Without a
  cached value the Gateway returns `-32029` and, when known, `error.data.retryAfterSeconds`.
- Dot chat (D-19): `akra/dots/messages` with `{ roomId }` answers `{ messages }`, the latest 30
  messages of that message room, oldest first, each with id, time, author name, a from-dot flag, and
  text; deleted messages are left out. The room id must be letters, digits, `-`, or `_`. Desktop opens
  this chat when the user clicks a dot. The chat is read-only until the user clicks "보내기 허용" and
  confirms a warning; the permission holds for that dot until the app closes. Then a composer
  appears and `akra/dots/send` with `{ roomId, text }` posts the trimmed text (1 to 8000 characters) to
  the room with a fresh `request_id` and answers `{ sent: true }`. When the service answers HTTP 400 or
  more, the error names the status and the service's short reason. Desktop reads the room on open, on "새로 고침", and when the dot finishes a reply (live state, below).
  While the dot works and the window is visible, it reads again every 2 seconds, because the service
  does not announce a new message; a message the dot posts before its reply appears then.
  Only while the live channel is down, after a send it reads again every 2 seconds until the newest
  message is a new one from the dot, for at most 45 seconds. The answer also carries `dotReadAt`, the
  time the dot last read the room; the chat shows "읽음" under the user's newest message before it.
  The chat follows new messages only while the user is at its end; "맨 아래로" returns there. A read that fails keeps the
  conversation and names the reason under it. After a send that the service did not refuse, but that failed, Desktop says that
  the result is unknown and that a second send can make a duplicate, and it reads the room again. When the room answers 30 messages, the chat says that older ones are not shown
  (`desktop/src/renderer/views/DotChat.tsx`).
- For Akra work on Windows, a Gateway started by Desktop looks for `AKRA_GITHUB_TOKEN`, `GH_TOKEN`, then
  `GITHUB_TOKEN`. It asks a trusted `gh auth token --hostname github.com` next. If no login is available it reads
  only the active GitHub CLI entry `gh:github.com:` in Windows Credential Manager. This works even when the
  Gateway cannot trust `APPDATA`. The Gateway keeps the folder checks, ignores repository credential helpers
  and requires a matching account before a PR write. A rejected API request never switches accounts.
  If the CLI is unavailable the repository lookup uses the same trusted curl transport as PR review.
  A manually started Gateway keeps the existing login paths.
- Throw to a dot (plan 65, #4446): `akra/dots/throw` with `{ id, workspace, task }` sends one task to the dot that the
  engine settings name, and answers `{ attempt, receipts }`. The work, the attempt, and the text are in
  `akra-work/akra-work.db` of the Akra home before the message leaves. The dot gets the GitHub repository of the folder
  (`owner/name`) and the base of its pull request: `parallel.integration_branch` when the user set it, or the default
  branch on GitHub. The same `id` never sends again: it looks in the room for a message whose answer was lost, and
  answers the stored record. An error means that this request sent nothing. A record whose first message has
  `sent: null` is unknown, except in state `failed`, which was not sent. After a restart the Gateway only looks in the
  room; it never resends an uncertain request. `akra/dots/throws` answers all records as `{ throws }`. `akra/dots/look`
  with `{ id }` observes that throw and returns `{ attempt, receipts }`. These methods are unknown
  (`-32601`) while the cloud host is off. `akra dots throw <task|-> [--workspace <path>] [--id <id>]` and
  `akra dots throws`, and `akra dots look <id>` use them through the Gateway. The answer of `throw` has the `id` and `delivery`: `sent` (exit 0),
  `not_sent`, or `unknown` (exit 1); repeat an unknown throw only with the same `--id`. The command
  writes that `--id` on stderr before it sends. The dot chat shows
  "Akra 가 보냄" on the messages that the records name. The person can write in the same room at any time. C2 (#4447)
  observes at a new completed-turn/working-to-idle live signal, at 5/15/45 minutes, or on `look`. Missed deadlines are
  consumed together on restart; there is no repeating read timer. A deadline whose result stays unknown is not used up:
  the host looks again after 1, 2, and 4 seconds, counts these looks in the ledger, and then uses it up. After the last
  one the ledger shows `deadlinesSeen: 3` with the `uncertain` receipt. A throw that used all its deadlines without a
  linked PR no longer wakes on the live signal: an answer or a PR that comes after 45 minutes shows only after `look`.
  A look reads the files and checks only of a PR that a reply, the branch name, or an earlier link names; the GitHub list
  tells the other open PRs apart. The first message asks for one branch name that the code makes from the attempt id. A PR is linked by one proof: its head branch in the
  same repository is exactly that name and no other PR has it, or native reply metadata of this throw names the PR. An
  attempt thrown without a branch name needs the reply. The repository, base branch, opening time, and other links must
  match too; an unreadable result stays uncertain. It records a receipt only when the result changed. It asks at most
  once, with a durable request id, and only at one of these times: from 5 minutes when the dot said nothing, and from
  15 minutes when the dot spoke but no PR is linked. Unlinked candidates do not make it earlier, except for an attempt
  thrown without a branch name. A dot ends its turn within seconds and works after it, so a live signal or `look` only
  reads. The receipt durably records the pending question before dispatch; the rate-limit wake is one-shot too, and a
  reserved request is only settled, never resent. The host never reviews or merges a thrown task. A passed throw
  stops automatic observations; `look` can explicitly recheck it. Up to three throws can wait for a result. A passed
  throw, and one that used all its deadlines without a linked PR, do not count; a linked one and one under repair do
  (`crates/services/src/application/service/akra_work/`, `src/composition/akra_work.rs`).
- Work cycle (plan 65 C4, #4449), off by default: the Gateway takes a work that already has chunks to its end: it
  throws a chunk to the dot, hands it to Codex in the repository kernel when the dot cannot do it, asks for repairs, reviews the PR with a
  separate read-only Codex thread, merges it into the base branch of the work, starts the next chunk, and reviews the
  merged result. Planning (below) writes these chunks, and `akra dots throw` never enters the cycle. The one
  switch is the file `akra-work/cycle-enabled` in the Akra home. The Gateway makes that private folder at its first
  start and reads the file only when it starts. Without the file the host only observes, as above. With it, the cycle
  runs after each observation, after the person speaks or answers, at the start, at the time that the last step named,
  and at the end of the budget. When the Gateway was off at that end, the next start tells it. It does not poll the ledger. Each work has one runner, so a review of up to 10 minutes
  does not stop another work. The host reads the repository of the folder again before each throw, hand-over, review
  and merge, and the account again before it reviews or merges the PR of a dot. When one of them changed, it stops and
  writes a question in the ledger. A step that fails is tried again after 1 minute three times and then after 5 minutes;
  after 13 failures it waits for the next event, and the third failure is told as a question.
  A dot that asks instead of working is answered: from the first deadline (5 minutes), a read-only Codex thread reads
  what the dot said for this throw after the last read, once for each new last message and at most every ten
  minutes. When the plan already has the answer, code adds those decisions to the ones that the chunk keeps and sends
  them to the room. When it does not, the chunk is dropped, the dot is told to stop, and the question goes back to
  planning, which can ask the person; the third such question of a work goes to the person at once. The words of the
  dot are not stored
  (`crates/services/src/application/service/akra_work/host/cycle.rs`, `cycle.rs`, `cycle/question.rs`,
  `dot_throw/words.rs`).
- The bots of Akra, the read-only Codex delegation, and the issue arbiter need Codex 0.145.0 or later. An older Codex can
  send the names of the user's own agents (#4658). With an older Codex, Akra does not call them, and the screen shows the
  installed version and asks for an update. Speech, plans and builds wait and use no calls or attempts, but the time
  limit of a build still passes. "다시 시도", new speech, or a Gateway start goes on after the update. An issue decision
  then waits for a person. When the version cannot be read, the call goes on, and an older Codex refuses the settings
  that Akra sends. Ordinary conversations have no such minimum.
- The bots of Akra do not get the user's global `AGENTS.md` or `AGENTS.override.md`, or `instructions` and
  `model_instructions_file` of the Codex config. When one of the four is set, or Akra cannot tell, the bots start
  isolated: they get the base text that the installed Codex has for the answering model (`codex debug models`) and
  today's local date. If Akra cannot read that text, it sends its own short one. Isolated bots can ask the person more
  questions in planning (#4691). When none of the four is set, the request stays as it is. Codex can leave out the two
  global files from 0.179.0. With an older Codex and such a file that is not empty, the bots wait, and the screen asks
  for 0.179.0. The read-only delegation and the issue arbiter still get the global files.
- Listening (#4752): Akra can ask what to plan, and the user can answer only "yes". When the last message before the
  first new one is an answer of Akra without a work, in the same folder, the listening bot also gets that answer (up to
  500 characters) and what the user said there (up to 1,000). New messages come first when the input is too long. The bot
  says if the new message goes on from them. If so, the goal of a plan starts with all of those words of the user, also
  when Akra asked twice. The answer of Akra is left out while a project that the bot saw for it is locked or forgotten,
  and when Akra cannot read that. The names of other locked projects are hidden in it, as on the screen. The words of
  the user are still given.
  Limit: what the bot saw is only in memory. After the Gateway starts again, the bot gets only the words of the user that
  the last answer heard: not the answer of Akra, and not the words from before an earlier question.
- Planning (plan 65 C6, #4451): a work that the listener starts from speech is planned by Codex. It only reads, so it
  runs when Codex is on in the engine settings and needs no `cycle-enabled` file. The plan writes the decisions, the
  questions and the sheet. What the code can answer is explored in the base branch of the work, also while a question
  waits; only what the person must decide is asked. When nothing is open, the split writes the chunks. Every decision
  needs a chunk that keeps it. Four or more chunks are reviewed first; a split that is sent back twice becomes a
  question. A small work gets one chunk without a split. Then the cycle takes the work. Without `cycle-enabled`
  nothing is thrown, and Akra says that building is off and did not start. When a decision changes, only the chunks
  that keep it, and the chunks that need those, are dropped and split again; a merged chunk gets a correcting chunk.
  Such a work may make 60 calls in 7 days. When that is spent, the choice "이어서 하기" of the question renews it. A saved
  engine setting and the end of the Gateway stop a planning call; it starts again when Codex is on
  (`crates/services/src/application/service/akra_work/plan.rs`, `host/plan.rs`).
- Dot live state (D-19): `akra/dots/watch` with `{ roomId }` starts a watch for that connection and
  answers `{ watching: true }`; `akra/dots/unwatch` stops it; a connection watches at most 8 rooms and
  its watches end with it. The Gateway then sends `akra/dots/live` notifications with `roomId`,
  `connected`, `working`, `activityLabel`, and `usingComputer`. It reads them from the service: it
  gets a signed WebSocket address from `GET /celsius/ws/user`, sends `connect` (presence `background`)
  and `subscribe` to topic `calpico-room-live:<room>`, then holds `POST /messaging/rooms/{id}/live`
  (SSE, through curl) open; the service pushes `calpico-room-live-state` on the WebSocket while that
  stream is open. It ends a connection that is silent for more than 60 seconds. It reconnects after 5 to 60
  seconds and reports `connected: false` in between. It reports
  `connected: true` only with a real room state: it sends nothing on its own when the channel comes
  up, and it skips a state whose threads are all still `attaching`, because that state does not know
  the turn status yet.
  Desktop watches the rooms of the first eight dots and the room of the dot that the user opened. To open a
  dot beyond that limit, it releases one other room, which then has no live state. A watched room that
  goes from working to idle counts as a reply: Desktop reads the chat again, marks the dot "새 답" in
  the sidebar until the user opens it, and shows an OS notification without the message text when the
  user is not looking at that chat. While the dot works, the chat shows a typing mark and the header shows the service's activity label
  (`crates/outbound/src/adapter/outbound/app_server/cloud_dots_live.rs`). A real send was verified once on 2026-11-14.
  The header shows "새로 고침" only while the live channel is down or after a failed read
  (`desktop/src/renderer/views/DotChat.tsx`, `desktop/src/renderer/views/dotSend.ts`).
- Dot side chat (D-19): the chat with a dot is not a main view. A click on the dot in the sidebar opens
  it in a resizable column at the right edge of the main window, beside the thread, home, or fleet
  view; a second click or the header's close button closes it. Below a window width of 1400 px the
  side chat and the right panel do not fit together, and the one opened last stays; when the window shrinks below that width with both
  open, the side chat closes
  (`desktop/src/renderer/views/DotDock.tsx`, `desktop/src/renderer/session/uiStore.ts`).
- Desktop side columns: in a window of 1152 px or less, the sidebar hides while the right panel or a side chat takes
  its place, and comes back when that column closes or the window grows. The sidebar button or `Ctrl+B` shows it again,
  and it then stays until the column closes. While the sidebar is hidden, its button has a dot when a thread out of view waits for an
  answer, or became unread or failed after the sidebar went away; the tooltip gives the count and the key that goes to the next one (`Cmd/Ctrl+Y`). "대화로 돌아가기" of a changes panel that
  covers the conversation has the same dot for that conversation (`desktop/src/renderer/sidebar/HiddenListMark.tsx`). The right panel leaves 440 px for the conversation first, or half of the
  body in a smaller window. In such a window the changes panel covers the conversation; "나란히 보기" puts it beside, "넓게 보기"
  covers again, and the panel opens next time as the person chose last. The handle at the left edge of a column moves with the pointer or with ←/→, and a double
  click restores the first width. The changed width stays after a restart
  (`desktop/src/renderer/design/useResizableWidth.ts`).
- Desktop storage panel (plan 64): the header shows the size of the disk, its free space, and the age of the analysis.
  "비울 만한 것" collects folders of the whole disk by size: build results, installed packages and caches that look
  rebuildable, linked Git worktrees, and other large folders. Nested folders count once. A folder opens with its full
  path, the checks of its repository, a way to show it in Finder or Explorer, and a way to add it to the draft of the
  open conversation. "모든 폴더" goes down one level at a time, with a file search and a treemap. The panel shows
  `cargo clean` and `git worktree remove` as text to copy; Akra never runs them and never deletes a file. Windows and
  macOS disks work. While an analysis runs, the panel shows how much of the used space it has read. When an analysis ends
  or fails while the panel is closed, a notice in the window (and the OS notification, by its setting) opens the panel.
  Details are in [storage analysis](storage-analysis.md) (`desktop/src/renderer/storage/`).
- Dot window (D-19): the side chat's "따로 뜬 창으로 옮기기" moves the chat to a 440 by 680 window that
  shows only that dot, and closes the side chat. The window's "본 창의 옆 칸으로 옮기기" moves it back
  to the main window that opened it and closes the window. The main process keeps one window per dot;
  a click on that dot in the sidebar focuses the window. The window loads the same renderer with
  `?dotWindow=<host>&dot=<id>`, opens its own remote Gateway connection, does not connect to `local`,
  and uses the main window's light or dark choice (stored in `localStorage`). The main process holds
  the send permission per dot while the app runs, so the side chat and the window ask once. The text
  in the composer moves with the chat in both directions. While a
  dot's window is open, that window shows the reply notification and the main window does not; the main window keeps
  its unread mark until the user sees the reply in the window
  (`desktop/src/renderer/views/DotWindow.tsx`, `desktop/src/main/index.ts`).
- Desktop remote hosts (plan 25, Desktop part of S2): Desktop reads `hosts` from `akra/gateway/info`. The
  command palette has one command for the remote section, "Dots 켜기 / 끄기" (above). The
  default is off, and turning it on shows a warning first. While it is on, each window opens one more
  Gateway connection per remote host on `/host/<id>` and the sidebar shows a section for that host,
  above the local work folders, with
  its threads. A remote thread opens read-only with `thread/read` and `thread/turns/list`. Desktop has no
  control that sends a turn, a resume, or an approval answer to a cloud thread; the user talks to a dot
  in the dot chat instead. The remote conversation
  does not use the kernel, changes, documents, or terminal panels ([Claude](#claude-conversations) differs). Remote state stays in memory. A connection that the Gateway closes with `1008` is not
  retried; the section shows a login message when the reason is `cloud login rejected`. The command and
  the section appear only when the Gateway registers a remote host
  (`desktop/src/main/gatewayConnection.ts`, `desktop/src/renderer/session/`).
- Desktop remote host writes (plan 37 A2, ChatGPT PoC): Settings has one "쓰기 허용" switch per remote host
  under "연결". All are off by default and are separate from "Dots 켜기 / 끄기". The Dots cloud host
  (`cloud`) has no switch and stays read-only. An allowed host shows in the sidebar even while Dots is off,
  with a new-thread button. Its threads open with `thread/resume`, and its view has a source banner (host
  name; its tools run without Akra approval and sandbox) and a composer. The session can send only
  `thread/start` (without `cwd`), `turn/start`, `turn/interrupt`, and `thread/stop`. It refuses approval
  requests with `-32601`, and it does not send `turn/steer`, compaction, fork, rename, or archive. The send
  button is off while a turn runs (`desktop/src/renderer/session/desktopSession.ts` `LIMITED_WRITE_METHODS`).
  Remote composer drafts and pending requests use the gateway endpoint, host ID and thread ID together;
  settings changes reconcile only affected hosts and do not restart unrelated connections.
- Desktop goal panel (plan 40, plan 51): while a ChatGPT conversation is shown and its host may write, the right panel
  has a "목표" tab. It opens by itself for a conversation with an unfinished goal, unless another panel or side chat is
  open, the window is 1152 px wide or less, or the person closed it for that goal in this window. While it is not
  shown, one line above the conversation has the state, the current step, the progress, and "목표 열기". The steps and
  the details ("실행 정보", "실행 기록", and "검증 근거" outside the result check) scroll; the next move stays at the
  bottom of the panel. A state has at most one emphasized button (`desktop/src/renderer/session/goalMoves.ts`); a
  running goal has none. The result check shows the result of each acceptance criterion above "검증 통과 확인". The "⋯"
  menu has the rest: automation, plan edit, state and account checks, pull request link, GitHub issues, a goal in a new
  conversation, and "목표 취소" last. Account problems and a blocked host allocation show without opening a menu.
  A cancelled goal offers "같은 목표로 다시" and "새 대화에서 같은 목표로". Both put its text in the goal input and send
  nothing. The first one is not there while the conversation holds another goal or an unsent goal text.
  An unsaved plan edit and an unsent answer to a goal question stay when the panel closes; the panel opens again in the
  plan editor until the edit is saved or cancelled.
- ChatGPT tool approval cards (plan 37 C3, ChatGPT PoC): when the delegated page shows a ChatGPT tool
  approval card, the shim sends an `mcpServer/elicitation/request` to each subscriber of the thread. The text
  says that ChatGPT wants to call `<app>`'s `<tool>`, that Akra clicks the ChatGPT card, and that the tool
  runs outside Akra's sandbox and approval. Accept clicks "Allow once"; decline and cancel click "Deny".
  There is no "Always allow" and no session-wide approval. Each connection gets its own request ID; a
  resume or OFF -> ON renews it, and unsubscribe or disconnect revokes it. The first current answer wins
  and the driver clicks it at most once; duplicate, stale, and late answers are dropped. A card that
  closes on the page, or that waits 50 seconds, is withdrawn with `serverRequest/resolved`; after 50
  seconds the page is asked to stop and the turn fails. A click with an unknown result is not sent again.
  The shim stores each card's result in the answer item's `akraToolApprovals`, and Desktop shows these
  lines under the answer. In Desktop only the `chatgpt-poc` host session answers these cards, and only
  while its writes are allowed; other remote hosts and Dots refuse them with `-32601`
  (`crates/outbound/src/adapter/outbound/chatgpt_shim/approval.rs`, `desktop/src/renderer/session/desktopSession.ts`).
- Desktop server requests (#2836): above the composer, Desktop shows a card for command and file-change
  approvals, extra-permission approvals (`item/permissions/requestApproval`; accept grants the requested
  profile for the turn or session, decline grants nothing), tool questions (`item/tool/requestUserInput`),
  and MCP elicitation (`mcpServer/elicitation/request`; form fields of string, number, integer, boolean,
  and enum types, or a URL to visit). A form with a field type Desktop cannot draw offers only decline and
  cancel. The content of a long command or file change scrolls inside its card. The title and the answer
  buttons stay in view, and the card says when there is more below. `serverRequest/resolved` removes a card that another connection answered. Any other server
  request is refused with `-32601`, and Desktop shows a notice that names the method.
  When the lines above the message box and a long draft need more than the window, the card gets smaller first: the conversation keeps 120 px, and the first line of the command and the answer
  buttons stay in view. While a card waits, a long draft shows five lines at most.
  A question or a form is not an approval: the sidebar, the notification and the conversation say that it waits for an answer.
  Before Codex calls a tool of an MCP server, the card shows every value that the tool gets, and **이 세션 동안 허용** when Codex offers it.
  "Always allow" is not offered: Codex would write it to its configuration file, and Desktop has no place to take it back.
  An MCP request with no field and no URL asks for consent to use a tool, so it stays an approval (`asksPermission` in `desktop/src/renderer/conversation/approvals.ts`).
  A question starts with its first choice, which the model recommends. It cannot be sent while every question is empty, and it says how many questions have no answer.
  An unsent answer of a form and an unsent line comment ("AI에게 피드백") stay in the memory of the window while the user looks at another thread, until the connection drops; a secret answer does not stay.
  When the user selects lines of a change, "AI에게 피드백" is right under the last selected line, and the form opens there. Ctrl+Enter or "초안에 담기" adds
  the comment to the draft, the comment shows under its line until it is sent, and the focus stays there for the next line. If that line is not on the screen, the form is above the input.
  Staging or a commit does not hold a comment back while the chosen new lines are still in their place. If that code changed, if the comment is on removed lines and the file has a new state,
  or if a linked document changed, the card says so and the comment is sent only after the user agrees to send the code as it was.
  After a line comment is sent, one line above the input says how many sent comments are not checked yet. The opened list shows the current code of a comment,
  puts it in the draft again ("다시 부탁하기"), or takes it off ("확인함", with undo). A changed line is not proof that the comment was followed, so only the user takes it off.
  A request whose result is not known, or that the server refused, has its own line until the user confirms it.
- The change panel lists each file of a new folder with its added lines, and each file counts in the review steps. A new folder
  with more than 200 files, and another Git repository in the folder, stay one row. Ignored files are not shown.
- In a folder without a Git repository, the change, graph, and Akra panels say so and do not show a Git error; the Akra panel does not
  offer a parallel run there. The issue panel says that it found no GitHub repository to connect and what it needs.
  The Akra panel says in Korean why a parallel run is blocked, and keeps the text of the kernel under "커널이 알린 이유".
- A command shows without the path of its shell, which Codex sends as a part of it (on Windows about 150 characters). The one-line
  summary also skips leading setup: output encoding, environment variables, and folder changes. A changed file shows its folder
  and name. An opened command and an approval card show the short command, and "셸까지 전체 명령" opens the whole one.
  The command and its output are two boxes, so a long command does not push the output out. The output of a failed or running
  command shows its end and follows new lines until the user scrolls up; the output of a good command shows its start.
- Desktop composer bar (plan 47): an open local conversation keeps its controls inside the composer. "+" attaches
  a file line range, images, or related documents; attached ranges show as cards above the text. The bar shows
  the model, reasoning effort, and permission of the next turn, and the context ring, which opens manual
  compaction. A compaction status and a choice that blocks sending stay visible while the popups are closed. After Codex
  accepts a turn, its settings are the current ones: Codex applies them to the later turns and sends its settings notice only to experimental connections.
  The permission button of a Codex conversation also chooses the way of working: "바로 일하기" or "계획부터 세우기", the plan mode of Codex.
  Codex keeps the mode of a conversation, also one that another app chose, until it is changed. The button says "계획 모드" while it is on. Desktop changes
  the mode right before the next turn (`thread/settings/update`, experimental API) and starts no turn when that fails. A last turn that ends
  with a plan has "이 계획대로 구현": it chooses "바로 일하기", puts a request in the message box, and sends nothing.
  A letter typed or a paste made in the conversation, outside a field, a panel, or a dialog, goes to the composer.
  The setting "보내는 키" chooses the key that sends: `Enter` (`Shift+Enter` is a new line, `Ctrl/⌘+Enter` sends after the running turn) or
  `Ctrl/⌘+Enter` (`Enter` is a new line, `Ctrl/⌘+Shift+Enter` sends after the running turn). It also holds for the answers to a question,
  for a dot, and for Akra. The `Enter` that ends a Hangul syllable never sends, and still makes a new line where `Enter` is one.
  A notice says when a field with a length limit cuts a pasted text, and when a field other than the composer gets a picture.
  While Desktop still reads a conversation, the composer shows its draft and takes text and pictures. Only sending waits until it is open.
  PNG, JPEG, WebP, and GIF images attach by paste, drop, or a button, up to 4 of 10 MB each. A spreadsheet copies its cells as text and as a
  picture; the text is pasted. They wait in the draft of their thread, in the
  memory of the window: moving to another thread keeps them, closing the app does not, so the app asks first. The new-thread screen takes
  them too, and a refused first message moves the text and the images to the draft of the new thread.
  "새 대화" chooses the folder of the open thread, or the repository of its isolated space. After a restart the
  new-thread screen chooses the last chosen folder, so an unsent prompt comes back with its folder, with its work place (the folder or an
  isolated space), and with the base branch that the person chose. A started thread clears the base branch: the next one starts from the current commit again. A deleted folder is not chosen, and a written prompt keeps
  its folder (`desktop/src/renderer/session/newThread.ts`). For an existing folder the screen names the branch, a merged PR of that branch, the number of
  changed and new files, and the commits that `origin` had at the last fetch and the branch does not (`desktop/src/renderer/views/folderState.ts`).
  A click opens the "변경" panel on that folder, which works there without a conversation. Text that a panel adds goes to the draft of the new thread. An isolated space starts from the current branch, which the form names, or from a
  chosen branch: `main`, `master`, `dev`, `develop`, and `trunk` come first, then the local and the remote branches.
  The start goes on when the person looks at another conversation during the preparation, and that conversation stays open. "새 대화" shows the
  running preparation again, for every folder. A failure during that time is a notice, and the prompt stays in the new-thread screen. Only "새 대화로 돌아가기" cancels the start.
  The form says when `origin` was last fetched, and "지금 가져오기" runs `git fetch origin`
  (`desktop/src/renderer/git/RemoteFetch.tsx`). It changes only `refs/remotes/origin/`, no local branch or tag, and it refuses a
  repository whose fetch setting writes elsewhere. For an existing folder the button is "최신 커밋 받기": after the fetch it fast-forwards the branch of the
  folder, but not when the branch has its own unpushed commits, dropped a remote commit, or a turn runs in the repository. A first message waits until the fetch ends. Desktop never fetches by itself.
  A conversation of the ChatGPT host has the same model and thinking-level buttons and an image button. It has no
  permission button: ChatGPT has no approval or sandbox policy.
  In the composer, Alt + , and Alt + . (⌥ on macOS) lower and raise the reasoning effort one level, as in the Codex CLI.
  The folder list of the new-thread screen has a search field when it has more than 8 folders. It leaves out the folders that are not on this PC now,
  such as a removed worktree, and says so when the chosen folder is one of them. Desktop reads this again when the window gets the focus.
  The new-thread screen has the same model, reasoning effort, and permission buttons. They show the Codex defaults of
  the chosen folder (`config/read`), and "기본 모델" or "기본 권한" when Codex decides the value later. Desktop reads them again
  when the user comes back to the window, because the Codex app can change them. The choice goes
  into the first message of that thread only: the next new thread starts from the defaults again. A permission that is
  wider than the default asks before the thread is made, and asks again after a change of folder.
  The change card of a turn has one line for each file: the name, the folder, and the lines of all edits of that turn.
  It shows 5 files and folds the others. Files outside the work folder come last, under the folder that they share, and
  open like a file link. "변경 검토" opens the "변경" panel on the work folder, or on the Git repository or worktree of the
  outside files. When a conversation changed another repository, the panel has one button for each folder, and the "변경"
  button in the top bar names the folder. "충돌을 정리할 터미널 열기" opens a terminal in that folder; it shows an open one
  again only when nobody typed in it. The kernel, line comments, the verification step, and the offer to archive after
  a merge stay with the work folder of the conversation.
  A table that is wider than the conversation scrolls in its own box, and a long path breaks anywhere, so neither moves
  the conversation sideways. Korean text breaks between words in the whole app; only a word longer than its line is cut.
  "참고한 기억 N" under an answer lists the notes of `$CODEX_HOME/memories` that Codex cited for it, with the file and the
  lines. A click opens the file at the line. Codex rewrites `MEMORY.md`, so the lines of an old answer can have moved.
  A turn whose commands made commits shows a card with those commits: the short id, the subject, and the line counts from the output of
  `git commit`. An opened row reads the changes of the commit from the repository of the conversation. The card of changed files knows only
  the edits that Codex made with its patch tool, and the commits also hold the files that commands changed.
  While a turn runs, its last group of steps shows the last three steps, and it stays open between two steps. A group shows all its
  steps after a click on its line or in the detailed view; until then it shows only steps that run, that failed, or that the person opened or
  focused.
  Text that a person pasted into Claude Code shows as a quote above the message, and above 6 lines or 400 characters it is folded. The question
  list and the title use only what the person wrote.
  A turn that a Codex schedule (heartbeat) started has no message from a person. It shows the saved request with the label "예약 작업이 보낸 글" and the
  answer without the tags of the schedule.
  A search or a lookup that found nothing, or whose result was cut short, ends with exit code 1. It does not count as a failure, and the opened step says so.
  The summary of a thought shows as one line, without a click. The same thought again shows once, and a summary above 300 characters opens on a click.
  A command step starts with the work: it leaves out shell setup, names for folders, imports, and helper functions, names the program
  and the first line of a script that the command hands over, and shortens long absolute paths. Opened, it shows the whole command.
  A step has a mark only while it runs, or when it failed, was stopped, or has an unknown result; success has no mark.
  A tool step names what it worked on: a file, a pull request number, a command, or a title from the arguments of the call. The other
  arguments stay behind "요청 인자 보기". The step of a stopped Claude command (`TaskStop`) names that command.
  A web search step names the page that it opened. Opened, it lists the pages that Codex found, with links to the default browser.
  A link to a markdown document in an answer opens the document in the "문서" panel, so a person can read it and write
  the next message. Its tables and pictures are drawn, its links start from its own folder, and the app reads it again
  when a turn starts or ends and when the user comes back to the window. "편집기에서 열기" opens it in the editor. The limit is 2 MB.
  The document that opens gets the focus, so the arrow keys scroll it and `Ctrl+F` / `⌘F` searches in it. In the composer and in the
  conversation the same keys search the conversation. The magnifier in the header opens the same search.
  A link with a heading (`guide.md#설치`, or `#설치` inside a document) goes to that heading by the rule of GitHub; a notice says when the document
  has no such heading. In an answer, `#설치` alone stays text.
  A document that a link in a document opened goes back to that document with "‹"; the first document goes back to the list. Each conversation keeps
  its open document, and each document opens at the paragraph that the person read last, in the memory of the window (`desktop/src/renderer/conversation/documentPlace.ts`).
  A file name that an answer or a document writes as inline code (`src/app.ts:12`) is a link too, when that file is in the work folder,
  or is the only file of the repository whose path ends so (`desktop/src/main/answerFile.ts`). A full path of a file or a folder that exists is a link too; a folder is shown in the file manager. Other code stays code.
  In an answer, a commit id written as inline code (`1a2b3c4`) opens that commit in the commit graph, when the commit is in the repository of the work folder.
  A number of two to five digits written as `#4420` is a link to that issue or pull request, when `origin` is on GitHub. Akra does not check that the number exists.
  Another file link, or a link to a line, opens the file at its line in the editor of the setting "파일을 여는 편집기", or shows it in the
  file manager when there is no editor. The setting lists the editors that Akra finds on this computer: VS Code and its relatives and Zed by
  their registered address, JetBrains products by their program (`desktop/src/main/editors.ts`). Without a choice it is the first one.
  A link to a png, jpg, gif, or webp image, a video, or a sound opens it in the app at the size of the window. A click on a
  picture that Akra made smaller for this shows the pressed place in its actual size, and one more click fits it again;
  the player can start from any place. A file that cannot play says so, and "파일 관리자에서 보기" shows it there.
  An HTML file opens in the default browser. Folders, programs, installers, `.cmd`, `.bat` and `.command` files, and
  office files are only shown in the file manager. A network path is refused, and a
  missing file gives the reason. A conversation whose files are on another computer shows the name without a link.
  A png, jpg, gif, or webp image of this computer in an answer is drawn up to 320 px high. A click shows it at the size
  of the window with a button for the file manager; a sent image opens the same way. A video is a link that opens the
  player. An image over 20 MB and an image that cannot be read are links to the file manager. The app does not load web images; they are web links.
  An image that the model generated is drawn from the record of the conversation, so it shows without its file and in a
  remote conversation. Desktop opens a local conversation without these images: it reads the turns and their items in pages
  (`thread/items/list` with `deferImages`, `desktop/src/renderer/session/turnPages.ts`), keeps the place of each image, and reads an image
  (`thread/images/read`) when it comes near the view. An image far from the view is released. The images that the user sent are
  read with the conversation. When the installed Codex or an old conversation has no item pages, Desktop reads the full turns. An image that the model looked at is one step of the activity, "그림 N개 봄", and opens there.
  In a finished turn with folded work, the generated images come together between the work and the answer. The last 24 show
  first, and "앞의 그림 N장 보기" shows the rest above them. A running turn, the detail level "자세히", and a turn that ended while the person read above keep each image where it was made.
  "그림 보기" next to the line of the work shows all pictures of that work in one place, 24 at a time: files that the model looked
  at (each file once, with its content of now), pictures in tool results, and pages of the browser tool. Files that no longer
  exist are only counted, and a file that cannot be read stays as a link. In the large view, the arrow keys go through the pictures of the same turn or of the same opened list.
  A command that still runs after its turn, such as a development server, shows above the message box: "실행 중인 명령 N개" opens the
  list, and "멈추기" stops one (`thread/backgroundTerminals/list` and `terminate`, `desktop/src/renderer/conversation/RunningCommands.tsx`). Its step says "아직 실행 중". While one runs, Desktop reads the list
  again every 10 seconds. The line does not show for remote and Claude conversations, and for a conversation that is open in another app.
  Codex unloads a conversation one minute after its last client unsubscribes, and ends such commands with it. Desktop therefore keeps the subscription of a conversation that the person left
  while a command, a turn, a reservation, a context compaction, or a Codex goal goes on there (it looks again every minute), and ends it after that, so that another app can go on with the conversation (`release` in `desktop/src/renderer/session/desktopSession.ts`).
  A ChatGPT conversation that the person left during a turn keeps its subscription, because it holds the right to approve.
  Closing the window also ends these commands after a minute, so the question before a close counts them, on every screen; the tray keeps them. Commands of a running turn are not counted. When a read fails, the last known list stays.
  Codex starts a queued message or an active goal by itself when a client subscribes to the conversation (`thread/resume`). Desktop opens
  a conversation that nobody has loaded without a subscription, reads both (`thread/queue/list`, `thread/goal/get`), and shows them in a card above the message box
  (`desktop/src/renderer/conversation/LeftoverCard.tsx`). Writing and sending do not subscribe until the person deletes the messages, pauses the goal, or presses "남은 일 시작하기".
  When Desktop cannot read them, for example with an old Codex, it subscribes as before. The text of deleted messages comes back with ↑ in the empty message box.
  A goal that is not complete shows above the message box as "Codex 목표" with its state (`desktop/src/renderer/conversation/CodexGoalLine.tsx`). It opens the text, the used time and
  tokens, and the buttons to pause, continue, or delete the goal (`thread/goal/set` and `clear`). A deleted goal can be restored for ten seconds; it comes back paused. Stopping a turn also pauses an active goal, because Codex alone stops only the turn.
  This is not the goal of a ChatGPT conversation.
  The plan that Codex writes in its plan mode (a `plan` item) is the answer of its turn: Desktop draws it as Markdown in a frame, and copy, find, and the fold of the work read it as they read an answer.
  A tool call shows the title that the model wrote for its code (`cua_repl.js`, `node_repl.js`), or the name of its app and action, and else
  `server.tool`. An opened call has the code or "요청 인자 보기", the pictures, and the text of the result.
  A result that Codex packed into one JSON text is opened first. A call of the Codex browser shows the page at the end of the call
  (`_meta["codex/toolSurface"]`). A result that Codex cut shows what is left and says so.
  A wait, a sub-agent event, and a function output are also steps, so they do not split the activity. A compaction, a
  review, a hook prompt, and the end of a browser task (`::browser-complete`) are one line of words, not an internal name.
  An opened sub-agent step shows the last text of that sub-agent. Desktop reads one turn summary of its thread at that moment
  (`thread/turns/list`) and does not open or subscribe to the thread. While the sub-agent works, the step says so and "다시 읽기" reads
  again. A cloud or Claude conversation has no such reading.
  When an image arrives later than the text and the end of the conversation is on the screen, the end stays there.
  A prompt that is longer than its field shows its lines and characters, and "크게 보기" enlarges the field to 60% of
  the window height. An empty prompt is small again.
  Another file or folder, an SVG for example, that is dropped or pasted puts its path in the text at the caret: a path inside the working
  folder starts at that folder. Nothing is read or sent. A remote conversation takes images only, because the path
  belongs to this computer. A file dropped on the terminal writes its quoted path and runs nothing.
- Desktop thread notices: one line above the composer says which MCP servers of the thread did not start, and
  shows the `warning` and `model/rerouted` notifications of Codex. The next turn removes the note about a changed model. A click shows the reason that Codex gave. A
  closed notice with the same reason stays closed in every thread and after a restart
  (`desktop/src/renderer/session/threadNotices.ts`). Codex sends these notifications when it loads the thread, so a
  window that opens a thread that is already loaded does not get them. Notices without a thread
  (`configWarning`) are not shown.
  A Codex hook that fails shows there with its event, reason, and file until the same hook runs well (`hook/completed`). A message that a `UserPromptSubmit` hook
  refuses does not stay in the conversation, so this line gives the reason each time, and ↑ in the empty message box gives the text back.
- Desktop next-turn approval and sandbox policy (#2832): the permission button in the composer bar
  shows the thread's current `approvalPolicy` and sandbox policy and where Desktop read them (the
  `thread/start` or `thread/resume` response, or `thread/settings/updated`). A value Desktop cannot read
  (a `thread/read` open, an unknown value, or the time after a turn that sent a new value until the
  next settings notification) shows "미확인". The user can choose `untrusted`, `on-request`, or `never`
  and `readOnly`, `workspaceWrite`, or `dangerFullAccess` (no network, no extra writable roots). Only
  the next `turn/start` carries the choice (`approvalPolicy`, `sandboxPolicy`); `turn/steer` never does.
  The app-server keeps the value for later turns. A choice wider than the current value, or any choice
  while the current value is "미확인", blocks sending until the user selects "넓은 권한 적용 확인".
- Desktop panel navigation (plan 48): the right-panel header shows the tabs that fit its width. The selected tab
  is always shown, and "+N" opens the other panels in a searchable menu. The top-bar "도구" menu and the tabs use
  the same groups and order (`panelDefinitions.ts`). The top bar shortens the thread
  title, the folder, and the branch before its buttons go to a second line. It shows the review button, the pinned tools, and
  the tools with something to report (documents, tech blog). The command palette opens every panel that is
  available now (`availablePanels`) and also finds commands by their id and by common words such as "linear" or
  "다크 모드" (`desktop/src/shared/commands.ts`). The "도구" and "+N" menus find a panel by the same words when no panel name matches. "위임" opens Tunnel while delegation is off.
  After the matching commands and threads, and before the matches in the text of conversations, it also shows what is not in its first list: the shortcut window, the connection diagnostics, the sidebar
  and the right panel, and each setting ("폰트", "절전"). A setting opens the settings at its group. The settings of one connection
  (hosts, extensions) are not in the palette. The settings search knows the same words.
  While a Korean word is typed, its last letter is not complete ("터민" on the way to "터미널"). When nothing matches such a text, the list compares it by
  keystrokes, so the lines do not disappear and come back (`desktop/src/renderer/design/typedFilter.ts`). The "+N" menu, the settings search, the pickers with a search field,
  the `/` list, and the task search do the same.
  From two characters on, it also asks the local Codex (`thread/search`) for that text in the messages and answers of
  threads that are not archived. It shows up to 20 matching threads with the matching line, and a click opens the thread at that text.
  A match in the first message of a thread that the palette already found by its name is not shown twice.
  Before the user types, the palette shows 6 threads above the commands: first the threads that wait for the user, then the unread,
  the running and the recent ones, without the open thread. Their order does not change while the palette is open, no thread is added, and the selected line stays selected. A thread is also
  found by the name of its folder.
  This request needs the experimental app-server API, so each window has a second Gateway connection for it and for the images
  of a conversation (`desktop/src/renderer/session/experimentalConnection.ts`); the connection of the window keeps that API off. When the search fails, the palette says so and still shows names and commands; when
  only Codex or only Claude Code fails, it names that one and shows the matches of the other. Each side has 15 seconds, and its
  matches appear when it answers; the selected line stays selected.
- Desktop keyboard focus: when the command palette, the find bar, a sidebar thread menu, the thread name field, the right panel,
  or the terminal closes, the focus goes back to where it was before (`desktop/src/renderer/design/useReturnFocus.ts`). A click elsewhere keeps its own focus.
  The palette, the shortcut list, and the diagnostics are modal: `Tab` stays inside them (`desktop/src/renderer/design/Overlay.tsx`).
- Desktop installed skills (#2383, plan 63): the "스킬" panel finds a skill, shows what it tells the agent to do, and puts it
  in the conversation. One line holds the installs with the same name and place (this project, my skills, included); if one
  tool has that name more than once, each install has its own line with its path;
  skills that the shown conversation can use come first. "넣기" adds `$name` to the draft of a Codex conversation and sends
  nothing. If two enabled Codex skills have that name, it adds `[$name](<path>/SKILL.md)`, because Codex ignores a plain
  name that is not unique. If the installs have different contents, the button says that it uses the Codex one. A Claude
  Code conversation of Akra has no such button: nobody has confirmed that skills work there (`--restricted`). A line opens
  the page of the skill: description, installs, the text of `SKILL.md`, and the file names. Main reads only a skill of
  the last list of that window, at most 256 KiB, and does not follow links. The search looks in names, descriptions, and paths.
  Each install is identified by runtime, host (`local` only), scope, and path. Codex installs come from `skills/list`;
  Claude Code installs come from `~/.claude/skills` and `<work folder>/.claude/skills` on disk (install state only). Only a
  real folder below `.claude/skills`, `.codex/skills`, or `.agents/skills` is writable. Plugin, system,
  and admin installs, linked folders, folders with `.git`, and other locations are read-only. A copy has no source until the
  user links one on its page (public GitHub `owner/name`, sub-path, and a policy: stable release, branch, or pinned
  ref), or links many from one repository in the menu. That form compares git blob hashes on the default branch and
  downloads no file. It selects only skills whose files are all the same; a skill with only the same name is for the
  user to select. "업데이트 모두 확인" checks every linked skill and asks GitHub once for each address. The list tells how many
  skills have an update, whatever the search is. Desktop never links by name or file date. The source ledger, snapshots, and the recovery journal
  are in `<userData>/skill-sources/`; nothing is written into the install folder for tracking.
  "지금 확인" resolves the ref to a commit without credentials and compares manifest hash v1 (sha256
  over every file of the skill folder, bytes as they are; rule in `desktop/src/main/skillManifest.ts`)
  of the skill sub-path only. A failed check keeps the last success and is never shown as latest.
  Apply and rollback run in the main process after a main-process confirmation: only the commit and
  hash of the last check, no merge, abort when local files changed after the preview, a snapshot of
  the previous files and ledger entry, and a journaled folder swap that is rolled back at the next
  start if it stopped. Downloaded files are never executed. Not shipped: `skills-lock.json` reuse,
  private repositories, scheduled checks, Claude Code plugin installs, and remote hosts
  (`desktop/src/main/skill*.ts`, `desktop/src/renderer/skills/`, `desktop/src/shared/skills.ts`).
- Kernel protocol (`akra/kernel/*`, plan 18 K3, protocol version 1 since the kernel spec of K4-1): a client sends `akra/kernel/attach`
  with a workspace and attaches to the kernel of the repository that holds it. The Gateway builds that
  kernel on first attach or after validating a registered automation restart candidate, and keeps
  it after clients leave while work or confirmed Gated/Auto automation remains, so auto-follow and
  parallel dispatch can continue. Worktrees of one repository
  share one kernel, which works in the primary checkout. An
  attach from an Akra parallel slot worktree, or to a repository without a primary checkout (a bare
  repository), fails. If another process (including older releases) owns the kernel of that
  repository, attach fails with `-32012`. After attach the client sends `akra/kernel/command` and
  `akra/kernel/query` and receives `akra/kernel/event` notifications; requests before attach fail
  with `-32011`, and a kernel that does not answer in time fails with `-32013` (a command may still
  run). No event arrives after the `akra/kernel/detach` answer. `akra/kernel/describe` answers with the
  kernel spec (protocol version 1): `methods`, `commands` (scope, summary, effect, idempotency, possible
  rejections, input and output JSON Schema), `queries`, `events`, `records`, `reasons`, `errors`, the meaning
  of the scope, effect, and idempotency values (`terms`), and the shared type definitions in `$defs`
  (JSON Schema 2020-12). The input schemas carry the rules the kernel checks (non-blank text, the
  length of `idempotency_key`). The state values of the parallel board (agent state, merge queue
  state, pull request validation state and phase) are closed lists in the spec. Fields have no description in the spec yet. The same value is checked
  in as `schema/akra-kernel-spec.json`. All reason codes are one list (`reasons`): command
  rejections and the reasons of `prompt_submission` events use the same names. Each reason and each
  error has `next`, an ordered list of steps a client can run as given: `wait_for { event }`,
  `wait { milliseconds }`, `query { name }`, `command { name }`, `method { name }`, `resend` (the same
  request; a command gets a new key), `ask_user`, and `stop`. A `wait_for` step has no condition, so
  the client matches the event to its prompt by `task_id`. A command rejection carries `reason`, `message` (the summary of the
  reason), and the `next` of that reason. A `prompt_submission` event with a reason carries the same
  `next`. When the kernel drops a queued prompt without a turn, the client gets `prompt_submission`
  with status `dropped` and reason `task_finished` (its task is already done or cancelled) or
  `rejected_again` (the one resend was refused again; the task stays queued). The `planning` and
  `parallel` queries and events carry the planning
  queue and the parallel state (pool, agents, merge queue, PR validation). The kernel reads the queue when it starts;
  `refresh_planning` reads it again. An attention query waits for that first read. If the read failed, the query
  fails instead of answering that nothing waits, and the next query reads the queue again. The `attention` query lists demands from kernel activity, planning, PR validation,
  open issue decisions, retained turn receipts and current delivery waits. Each item has `id`,
  `cause`, `subject`, `revision`, `summary`, `next`, and an optional source timestamp `updated_at`.
  A decision uses its existing ID and revision, and includes the issue coordinate for navigation.
  The latest failed, interrupted or lost kernel turn remains visible until a later turn starts
  on that thread. An unknown terminal outcome is not evidence of failure. A turn that a Desktop
  connection started with `turn/start` is recorded as `observed_turn_ended` in the running kernel of
  its folder (#2818); only its failure is an item, a user interrupt is not. It does not hold the
  kernel turn slot, and a later turn on that thread replaces it. Without a running kernel, or when the
  connection closes before the turn ends, nothing is recorded. A successful `gh pr create` command
  item in such a client turn, matched with a fresh GitHub read of the same open PR and the worktree
  branch and head, opens one `pr_creation_offered` item per PR (#2819, plan 20 §6.1). It carries
  `expires_at` (10 minutes). `decide_pr_creation_offer` (`register` or `ignore_once`, with the item
  revision) closes it once as `pr_creation_offer_resolved`: `register` reads the worktree and GitHub
  again, records the PR once and starts one defensive PR review unless review is off; changed evidence
  closes it as `evidence_changed`. Model answer text never opens an offer. A blocked delivery
  contributes `criteria_not_met` or `evidence_stale` only for the stage it is currently waiting
  on. Passing rechecks and operator blocks do not inherit old observations.
  The kernel stores no second copy of a demand. Reading an item does not resolve its source.
  The `history` query (`{"type": "history", "after": <cursor>, "limit": <n>}`) pages
  through the kernel decision log in record order and answers with `records`, `next_after`, and
  `recorder` (the recorder state; `degraded: true` means this kernel lost records, so a restart
  restores less); send `next_after` as the next `after`. Each new record also arrives live as a `recorded` event with the
  same `sequence`; after `resync`, read `history` after the last sequence seen. Approval requests and
  their ends are records (`approval_requested`, `approval_resolved` with `accepted`, `declined`,
  `timed_out`, `withdrawn`, or `lost`); a restarted kernel records the approvals of the previous kernel
  as `lost` and cannot answer them. `akra/kernel/command` accepts an optional `idempotency_key`
  (1 to 128 characters) and answers a recorded command with
  `operation { op_id, state, next { query, after }, replayed }`: `op_id` is the sequence of the
  `command_received` record, `state` is `accepted` or `rejected` (the result of the admission), and
  the progress of the command is the log after `op_id`. The `operation` query
  (`{"type": "operation", "op_id": <id>}`) answers with the current `state` of that operation and its
  `records`: `accepted`, `running`, `done`, `rejected`, `failed`, `lost` (the kernel was built again
  while the operation was open), or `unknown` (no command record has that id, or it is older than the
  retention limit). The kernel computes the state from the records. The `command_received` record
  carries `caller`, the name the connection gave in `akra/kernel/attach` (`client_name`, at most 64
  characters; it is not authentication), so the log says which client sent a command and which
  client decided an approval. The kernel, not the inbound adapter, checks the `effect` of the spec: a
  `destructive` command without `confirm: true` fails with `-32010`, is not run, and is not recorded.
  The `command_received` record also
  carries the `completion` rule that applied when the kernel received the command; a command received
  by an older kernel has none and stays `accepted`. A `submit_prompt` that the kernel still prepares
  is `accepted`; it becomes `running` with its first later record. Each command in the spec has
  `completion`: `accepted` (it ends when the kernel accepts it), `records` (it ends with a later
  record, for example `submit_prompt`, `stop_all`, and `create_task`), or `unreported` (no command of this version; it is the rule of commands that an
  older kernel received, and their state stays `accepted`). `rename_session`, `steer_turn`,
  `stop_all`, `decide_approval`, and `reset_planning` end with `command_completed` when the request
  of the command returns: `done` if it succeeded and `failed` if it did not. A failed request
  writes its cause into `command_completed.detail` as text for a person. `stop_all` ends with its
  first stop request; the kernel may send the stop again after a turn starts. A command that the
  kernel accepts but that does nothing (a rename while the session list loads, a stop while another
  stop is in flight, a reset while a planning operation runs) ends as `failed` at once. A
  `submit_prompt` ends with the `turn_ended` record of its turn, or with
  `command_completed` when no turn ran (failed preparation, hand-over to parallel slots, a turn
  submission that closed before a turn started), or with the settlement of its queued prompt. A
  queued prompt is `running`, not an end. The records of a `submit_prompt` carry its `op_id`
  (`thread_prompt_queued`, `thread_prompt_settled`, `turn_submitted`, `turn_started`, `turn_ended`).
  A restarted kernel records the turns of the previous kernel as `turn_ended` with `lost` and its
  other open operations as `command_completed` with `lost`; a queued prompt keeps its operation and
  the new kernel submits it again. A resend with the same key and the same command does not run again and gets
  the first receipt with `replayed`; the same key with another command fails with `-32014`. A refused
  command keeps its refusal for its key; send a new key to try again. Keys are shared by all clients
  of the repository kernel, so a client uses a random key for each command. Keys are remembered while
  their record is in the log (the latest 10,000 records), also across a kernel restart that wrote its
  records; a crash can lose the latest keys. A kernel without a log refuses a command with a key
  (`-32015`). A `submit_prompt` that the kernel refuses before preparation (`busy`,
  `preparation_active`, `foreign_workspace`, `parallel_mode`, `parallel_mode_unknown`)
  now also answers with `rejection` and `state: rejected`. A thread that the kernel does not know is
  not refused at once: the command is accepted, the kernel reads the session list again, and then
  decides. If the thread is still not in the list, the operation ends as `failed` with the reason
  `unknown_thread` (its `next` is `ask_user`), and the `prompt_submission` event reports the refusal.
  If the kernel cannot read the list, the reason is `session_list_unavailable` instead: `detail` of the
  `command_completed` record gives the cause, and `next` is a short wait and a resend. The session catalog lists the threads of
  every repository; `foreign_workspace` refuses a thread whose catalog `cwd` is outside the client's
  workspace and outside its parallel pool (`<name>-akra-worktrees/<hash>/akra-pool`), so no planning task of this kernel is made for it. `load_sessions` and `refresh_planning` are not recorded and
  have no receipt. While a client is attached the kernel refreshes the parallel supervisor snapshot, and the
  first attach runs one supervisor inspection that does not change the pool (it runs the push readiness
  check).
- A repository kernel with a log observes the git state of its workspace: the checked-out commit and
  branch. A separate thread reads it about every 30 seconds; when it differs from the last record, the
  kernel writes a `repository_changed` record (`head`, `branch`, `previous_head`, `previous_branch`).
  One record can cover several changes. The record does not say who made the change, so commits by an
  Akra turn, by the user, and by an agent that Akra did not open look the same. The record has no thread
  (`thread_id` is empty in `history`). A new kernel starts from the last recorded state, so a change made
  while no kernel ran is one record; the first observation in a log has no `previous_head`. The newest
  `repository_changed` record is kept when old records are trimmed. Other
  worktrees of the repository, other branches, and uncommitted file changes are not observed.
- A kernel with no attached client and no remaining work (turns, approvals, auto-follow, evaluation,
  planning work, parallel mode on, running parallel work, or confirmed effective Gated/Auto
  automation) for 10 minutes is unloaded and releases its repository lock. The next attach starts it again. Gateway shutdown stops the
  kernels before the upstream app-server.
- The kernel uses the Gateway upstream app-server through its own `codex app-server proxy`
  connection, so a client can `thread/resume` a thread that the kernel runs and receive its turn
  notifications live.
- Without a separate Gateway binary, the native launcher uses its embedded daemon entry.
  The CLI conversation relay creates blank threads and reads metadata; it does not send a model turn.
  Desktop uses its Gateway connection. Neither client takes the Gateway's writer lock or falls back
  to a fullscreen owner when startup fails.
- One Gateway runs per user: a second instance exits with `another akra-gateway is already running`.
  Child processes are contained (Windows job objects) and end with the Gateway.
- `AKRA_GATEWAY_RECORD=1` records each session's text frames as JSONL under the user-private
  `$AKRA_HOME/recordings/`. Recordings contain real conversations and must not be committed.
- Admin and Telegram keep their own stdio app-server (plan P-08).

## MCP Hub

The MCP hub keeps one user-level set of MCP servers and their logins for every session and for Akra
itself ([plan 21](../plan/21-akra-mcp-hub.md)). Sessions do not load the tool schemas; they find and
call tools on demand.

- `akra mcp servers|add|remove|login|search|describe|call` prints JSON. `add <name> --url <https-url>`
  registers a streamable HTTP server (plain http only for localhost); `add <name> -- <command> [args...]`
  registers a stdio server. `call <server> <tool> [<json-object>|-]` reads the arguments inline or from
  stdin and exits with 1 when the tool result has `isError: true`.
- The command does not resolve repository configuration, so it runs in any directory.
- Engine: a hub-only `codex app-server` with `CODEX_HOME=$AKRA_HOME/mcp-hub`. When `akra-gateway` runs,
  `servers`, `search`, `describe`, and `call` go through its hub (`akra/mcp/statuses`,
  `akra/mcp/catalogs`, `akra/mcp/call`); otherwise the CLI uses its local backend. Codex owns the MCP transports, OAuth, and token storage and refresh. The
  registry is `$AKRA_HOME/mcp-hub/config.toml` in Codex `[mcp_servers.<name>]` form; extra Codex keys
  written by hand are kept.
- Write policy (#2830): `$AKRA_HOME/mcp-hub/write-policy.toml` lists write tools per server
  (`[servers.<name>] write = ["tool", ...]`; `"*"` marks every tool of the server, and `read = [...]`
  takes tools back out). Tools that the file does not list are reads and run as before; with no file,
  every tool is a read. A write call runs only after approval in Akra Desktop: the Gateway shows a card
  (`akra/mcp/writeApproval/requested`) in every local Desktop window, the first answer decides, and the
  call fails without running when the answer is decline, when no answer comes in 120 seconds, or when no
  Desktop is connected. Only a connection that sends `akra/mcp/writeApproval/subscribe` (Desktop does
  after `initialize`) is an approver, so the `akra mcp` connection that makes the call never counts. A window
  that subscribes while a call waits also gets the card, so a reload or a reconnection does not lose it. A late answer is ignored, and a retry asks again. When the
  connection that made the call closes first, the card goes away and the tool does not run. Without a Gateway, `akra mcp
  call` refuses write tools. When the file cannot be read or parsed, no tool call runs.
- `call` opens an ephemeral thread with only the target server enabled. `servers`
  connects every enabled server. Requests that app-server sends to the hub (MCP elicitation and others)
  are declined.
- `search` uses server-specific tool catalogs in the private
  `$AKRA_HOME/mcp-hub/tool-catalog.sqlite` cache for 10 minutes. A fresh entry needs no app-server.
  Missing or expired entries refresh only that server. Full schemas are cached, but authentication
  and connection state are not; `servers`, `describe`, and `call` remain live.
  Configuration and configured credential-environment changes invalidate cache identity.
  Add, remove, login attempts, and explicit Gateway reload invalidate the generation.
  Idle shutdown and normal Gateway shutdown preserve catalogs. An in-flight old generation cannot
  restore invalidated entries. Failed discovery is not cached, including authentication failure.
  Search skips a server that cannot start and logs a warning. It fails only when no server answers.
  Cache read/write failures use live discovery; explicit invalidation failures are reported.
  Unannounced remote schema or account changes may remain visible in search until expiry.
- `login` prints the authorization URL on stderr and waits up to 10 minutes for the OAuth callback.
- The Gateway starts the resident engine on the first request, reuses one ephemeral thread per server,
  handles one request at a time, drops the engine after an error, and stops it after 10 idle minutes.
  `akra mcp` sends `hubHome` with every request; a Gateway that serves a different hub answers `-32040`.
  Requests without `hubHome` (Desktop) use the Gateway's own hub. The CLI
  falls back to its own engine only when it cannot connect, gets method-not-found or `-32040`, or the
  Gateway closes with 1013 before reading; any other failure after sending is an error, so a tool call
  never runs twice. `add`, `remove`, and `login` run in the CLI and then send `akra/mcp/reload`.
- When the registry has at least one server, the hub writes
  `$AKRA_HOME/mcp-hub/agent-skills/akra-mcp-hub/SKILL.md`, and every Akra app-server connection
  registers that folder with `skills/extraRoots/set` right after `initialize`. A failure only leaves
  a warning. Connections opened before the first server was added do not see the skill.
- `akra mcp skill install` writes the same skill to the user's Codex home
  (`$CODEX_HOME/skills/akra-mcp-hub/SKILL.md`, default `~/.codex`) and adds the full path of the `akra`
  executable. Codex sessions that Akra did not open read that folder, so they can use the hub too.
  `akra mcp skill status` and `remove` print the same JSON (`installed`, `path`); `remove` deletes only
  that file and the folder when it is empty. While the installed copy exists, Akra connections do not
  register the hub folder, so a session sees the skill once.

## Work Context

The Gateway records the external documents that a thread mentions, without a model call
([plan 22](../plan/22-akra-work-context.md)).

- `akra/context/thread { threadId }` reads the thread items that are new since the last call
  (`thread/items/list`, newest first, stops at the last read item), finds documents in user and agent
  messages, commands, and MCP tool arguments, stores them, and returns
  `{ resources: [{ kind, key, url, title, source, firstSeenAt }] }`. Command output and tool results are
  not read.
- Recognizers (`crates/domain/src/domain/work_context.rs`): Notion pages, Jira issues (`<site>/browse/KEY-123`), and
  GitHub pull requests and issues. A new service is one `ExternalResourceRecognizer`; the ledger, the
  Gateway, and Desktop handle only the kind name.
- Ledger: `$AKRA_HOME/work-context/ledger.sqlite` with documents, document-to-scope links (`thread`,
  `repository`, `task`, and `path` scopes), scan markers, the last checked version of each document, and
  the version each scope read or confirmed.
- Desktop reads the open thread's documents when a thread opens and when a turn ends, shows the count
  on the "문서" button, and lists them by kind in the "관련 문서" side panel. The panel first lists the files of
  this computer that the answers of the loaded turns link to, the latest first, with the words of the link and the folder;
  the count includes them. A file opens like the link in the answer. A link to a line of code is not in the list.
  Claude writes file names as code, not as links. A document, picture, video, or sound that an answer names as code is in the
  list too, by its file name, when Desktop finds one such file in the folder of the conversation or in its repository.
  "앞의 대화에서 파일 더 찾기" reads one more page of older turns.
- Changed documents: `akra/context/refresh { threadId }` also asks a version provider for the current
  version of each document whose last check is older than 5 minutes (at most 20 documents per call,
  stops after 3 failures) and returns the same list. Each resource has `changed` and
  `versionCheckedAt`. The first version a thread checks is its read version; a later different version
  sets `changed`. `akra/context/markRead { threadId, kind, key }` makes the checked version the read
  version. `akra/context/thread` asks no external service.
- Repository scopes (#2481 A03, first slice): `akra/context/attach { cwd, scope, url, source? }` links one
  recognized document to a scope in the repository of `cwd`. `scope` is `{ kind: "repository" }`,
  `{ kind: "task", taskId }`, or `{ kind: "path", path }`. The repository is the planning repository
  identity, so worktrees of one repository share scopes and a new repository at a reused folder does
  not. `path` is relative to the repository: `\` becomes `/`, `.` and empty parts are removed, and
  absolute paths or paths that leave the repository are refused. Symbolic links are not followed.
  `source` is `user` (default), `agent`, or `tool`. Attach asks the version provider like `refresh`
  and keeps the first confirmed version. `akra/context/list { cwd, scope }` returns the scope's
  documents from the ledger only. Every resource also has `confirmedVersion` (the read version for a
  thread) and `currentVersion` (the last checked version); `changed` compares them. The ledger keeps
  only the document identity, address, and versions, never document text.
- Version providers (`ExternalResourceVersionPort`): GitHub reads `updated_at` of the
  pull request or issue with `gh api --hostname github.com`, with `AKRA_GITHUB_TOKEN`, `GH_TOKEN`,
  `GITHUB_TOKEN`, or the stored `gh` login. Jira reads `updated` in the Gateway with the login that
  `akra/providerCredentials/*` stores. No Desktop connection is necessary. Without a stored login for
  the same site the document is skipped, without spending the failure budget.
  Notion uses the registered `notion` MCP server and its existing login. It fetches
  the page by ID with `notion-fetch` (or the connector's `fetch` alias), reads
  `page_last_edited_at`, and normalizes the timestamp to UTC. It shares the Gateway's
  resident hub backend. Tool errors, missing edit metadata, and invalid timestamps
  leave previous versions unchanged. Page content is not stored in the version ledger.
- Jira site identity includes the origin, non-default port, and context path. Root-site keys remain
  compatible. The first ledger open after this change schedules existing Jira threads for recollection.
  Old links retain a `legacy:` key until their exact URL is recollected; they cannot supply versions.
  This preserves references outside the 5,000-item recollection limit without assigning a potentially
  collapsed legacy identity to the wrong installation.
- Desktop calls `refresh` after the list is shown, marks changed documents with "바뀜", shows
  `문서 N · 바뀜 M` on the button, and calls `markRead` when the user opens a changed document.
- Limits: ephemeral threads and threads without turns have no items to read; the first read of a very
  long thread covers the newest 5,000 items.

## Project Context

The Gateway can keep and search what past Codex conversations decided, for each project on this computer
([plan 65 D1](../plan/65-d1-context-store.md)). On a new installation it starts reading Codex conversations
as soon as the server is ready and idle, before the user picks any locks. In Desktop, **설정 → 대화와 AI → 프로젝트 맥락**
shows whether it is on and the reading progress. The same screen
turns it on and off, pauses the reading, locks and forgets a project, and deletes the searchable copy. It also reads
the Claude Code conversations of this computer after the user agrees to that. Collection and search do not call a model.

- On startup, the Gateway writes the initial setting only if configuration loaded and the Akra home is
  an empty directory before the run directory is created. Any sign of previous use preserves existing
  settings, locks, forgotten projects and paused reading. An existing home without a context ledger
  stays off. Restarting after switching off leaves it off. This change neither downloads a search model
  nor enables Claude Code, work across projects or the automatic cycle.
- After startup, `akra/project/configure { enabled, lockedProjects }` on a local connection is the only switch. While it
  is off, `akra/project/status`, `akra/project/list`, and `akra/project/claude` answer, the other `akra/project/*`
  requests return `project_context_disabled`, no conversation text is read, and `$AKRA_HOME/context/` is not created. The list
  shows the projects (from the folders of the conversations) so that a user can lock some before switching on.
- Files: `$AKRA_HOME/context/context.sqlite` holds the projects, pieces, locks, and forgotten projects.
  `talk-index.sqlite` holds the searchable copy of the conversations. Text that looks like a secret is not
  written. Only the index can be deleted: stop the Gateway, delete the `talk-index.sqlite*` files, and the next
  start reads the conversations again.
- Collection reads one page at a time in the background and only while no Codex turn that a client of this Gateway
  watches is running. It continues when a turn ends, when the Codex server becomes ready, after a request that
  changes or lists projects, and after a question to Akra; it does not poll. A Gateway stop does not wait for a read.
- Claude Code: `akra/project/claude { read }` records the answer of the user, and `claudeTalks` in the status shows it.
  A user who turned context on before this answer existed has not agreed. Without the answer, no file under
  `$CLAUDE_CONFIG_DIR/projects` (default `~/.claude/projects`) is opened for the context. Desktop asks only while
  **Claude Code 대화** is on, and says that matching text also goes to the Codex that writes the answer.
  - Before the first start, the answer stays in memory. The list then also shows projects used only in Claude Code, with
    their number of conversations, so that the user can lock them. The first start records the answer.
    An answer that the user leaves without the first start is taken back.
  - When context is on, a project used only in Claude Code is added as locked, also when it appears later. The user can
    unlock it. If the Claude Code list cannot be read when the user answers, the answer is refused.
  - Read: the text of the user and of Claude, from conversations of a person (the terminal and Desktop). Not read:
    tool input and output, reasoning, system text, compaction summaries, subagent files, and `claude -p` runs.
  - `read: false`, turning context off, and turning **Claude Code 대화** off in Desktop take the answer back. The
    reading stops. Text that was read stays searchable, and its project stays in the list, until the user forgets the
    project or deletes the searchable copy.
  - A failure of the Claude Code list or of a read does not stop the Codex conversations.
- Search: `akra project find --query <text> --json` or `akra/project/find`. A locked project is not searched
  unless it is the current project or the request grants it.
  - Text of other projects can say the name or the folder of a locked project. The answer of a search, the text that goes
    to a bot, and on the screen the quotes and every answer of Akra show `(잠긴 프로젝트)` in its place. The answers show it
    also while context is off. When the locks cannot be read, an answer with sources is left out and the other answers
    stay as they are. The ledger and the index keep the original text, so unlocking brings it back. An edit of a
    quote keeps the hidden name when the marks stay. A name in English letters and digits is hidden as a whole word;
    every other character ends the word. A name with a Korean letter is hidden wherever its letters are, also inside a
    longer word, so a short common name hides much text.
  - Not hidden: words that the user says, text that a bot wrote in a work before the lock, a path in another encoding
    (`%20`), an English name joined to other English letters (`myShopApi`), and the name of a
    forgotten project. Akra does not keep that name, so it cannot find it.
  - A lock covers one project, not one app or topic. When a project that is not locked has a conversation about the same
    app, that text is searched and quoted. To keep an app out, lock every project that has a conversation about it.
- Search model: Desktop can download one model (`multilingual-e5-small`, 135 MB) for a search by meaning. It asks
  for this apart from the other answers, and shows the size, the source (Hugging Face, which sees the IP address), and
  that no conversation text is sent there. It offers this only when the Gateway answers `akra/project/model`, which is
  also answered while context is off.
  - The model is `intfloat/multilingual-e5-small`, which has the MIT license. `model.onnx` is the 7-bit int8 file that
    `Xenova/multilingual-e5-small` made from it (`onnx/model_quantized.onnx`). That repository names the original model
    and does not state a license itself. `tokenizer.json` comes from the original repository. Akra does not ship these
    files: the PC of the user downloads them from Hugging Face. This file gives the same vectors on x86 processors with
    and without VNNI.
  - Only the pinned commits are downloaded, over HTTPS. A file is used only when its size and SHA-256 match. The files go
    to a temporary folder and appear at once as `$AKRA_HOME/search-model/<commit>/`. When the
    connection is lost, or sends nothing for 20 seconds, Desktop continues from the received bytes, up to 5 times. A stopped
    or failed download is deleted. It needs 335 MB of free disk space.
  - To delete the model, Desktop writes `search-model/removing`, tells the Gateway to let the files go
    (`akra/project/model { use: false }`), and then deletes them. After a restart it continues. The Gateway deletes what
    it made with the model before it answers.
  - With the model, the Gateway prepares the read messages for this search, the newest first. It does this only while
    context is on, the user has not stopped the reading, no conversation remains to be read now, and Codex runs no turn.
    It stops when a turn starts. Until nine of ten messages are prepared, and without a usable model, the search uses
    the words only.
  - `akra/project/model {}` tells the state (`absent`, `making`, `ready`, `broken`) and how many messages are prepared.
    `akra/project/changed` announces only a change of the state; Desktop asks for the number every five seconds while the
    settings show it. A change of the state does not change `lockChanges`.
- When it is on, Akra also uses the search to answer what the user says to it, and keeps decisions with their source.
  The answer takes the projects from the ledger and does not list the conversations to know them. Only the source of a
  piece of kind `state` is read again, and that can need the Codex server. New conversations are looked for behind the
  answer, so the first question in a new folder can have no current project.
  Akra then takes no other project as the current one, and says so if it could not keep a decision. A later question
  knows the project.
  The first call gets at most 10 excerpts and 6,000 characters of input. When the first answer does not cover all that
  was asked, or asks which project is meant, the bot gives other words and Akra searches once more. The second answer
  replaces the first one, also when the first one cited a record. The second call gets the kept pieces of the first call
  again, and excerpts that the other words find. A decision and a new work are not searched again.
  Only this second call gets up to 20 more excerpts and 16,000 characters. Each excerpt names its project.
  When the folder of the question is a known project, the second call also gets up to 5 more excerpts of that project.
  They are the first to go when the input is too long.
  For V2 answers about past work, Akra compares each cited project with the projects identified in
  that question. A quote from a conversation must appear in the supplied excerpt. When the bot
  identifies an app by name, that name must appear in the question and in the evidence.
  If the check fails, Akra withholds the answer and its citations. When a project is locked, partial
  and unverified answers say that locked projects were skipped. The notice gives no project name or
  indication of whether a locked project holds the answer.
  V2 displays the verified quotes in the answer. If a cited project or a project used to write a quoted
  decision is locked, forgotten or unavailable, the Gateway withholds both the answer and its citations.
  If verification takes longer than 25 ms, the Gateway hides the quote and returns ordinary speech and
  work status. It allows up to 25 ms more to check which project names to hide.
  Desktop removes these replies while it checks changed permissions. Unlocking restores access to the
  original reply. An old quote without a saved project generation cannot be authorized by a reused ID.
  It gives matching pieces to the bots that build a work, records what each attempt read, and asks before it gives a
  piece of a locked project.
- When a work is done, its decisions go into the project with the question, the answer, who decided, and the source.
  Just before the end, one bot call from the budget of that work reads the replies of the dot that built it, for facts
  with a source that opens. Not given back: stopped works, borrowed or locked answers, words of a replaced attempt,
  words of a dot that got text of a project that is now locked or forgotten, and a fact without a source. Works that ended before the switch was on give back their decisions when it is turned on.
- A bot can write a decision, a fact, or a kept text after it saw another project. Bots get such a text only while each
  of those projects is open: a lock hides it, an unlock shows it again, and it stays hidden after one is forgotten. The
  list in the settings still shows it, and an edit does not change this. An older Akra does not hide it. What the user
  decided in their own words stays: Akra then keeps those words, and writes the task of the work or the number of the
  message in the place of a question from such a bot. An answer picked with a button, or words that say nothing without
  the question ("yes, that one"), is the text of the bot.
  A failure does not change the work; the next start, or a later turn end (at most once an hour), tries again. A source
  that does not open is tried for 7 days.
- Sources that can be opened: what the user said, a conversation item, a commit, a file at a commit, a pull request, and
  a document linked to the repository. The service of a pull request or a document is asked only when a piece is added; the list and the search use no
  network.
- Only text of a locked project, 8 characters or more, stops a hand-over (in the task) or a review (in the change).
  A review also stops when a piece of a project that is now locked or forgotten was given and its record cannot be read:
  forgetting deletes the record, and the record is not read while the switch is off. Akra asks the person.
  Exception: a Codex attempt that got a piece of its own project does not stop for that project after it is forgotten.
  The same check is made for what the reviewer wrote about that change before a bot gets it: the reason in the task that
  fixes a pull request, and the task that repairs the merged result. The listening bot does not get the last line of
  that review while one of those projects is locked or forgotten.
- Locking or forgetting a project does not remove code that is already on a branch. Codex that continues from the last
  commit of an earlier pull request reads that code.
- `akra/project/changed` tells each local connection that the settings, the pieces, or the reading state changed. It
  does not say what changed: the client reads the status and the list again. While conversations are read, it comes at
  most once every five seconds. `lockChanges` counts how often a lock, a forgotten project, or the switch changed since
  this connection started. When it is larger than before, or an older Gateway does not send it, Desktop hides the
  project names of the works until it has read the list again.
- `akra/project/forget` deletes the pieces and the index of a project. Its conversations are not collected again,
  also after the switch is turned off and on. The conversation with Akra stays, with the text that each answer read.
  Later conversations in that repository are not collected either: while the switch is on, Akra keeps their ids, so they
  stay out also when the folder is moved again or removed.
  A new repository in the folder of a forgotten project does not appear in the context. In another folder it appears.
  The settings list each folder that is left out for this reason and still exists, and show the reason. Akra keeps no
  path of a forgotten project: the folders come from the original conversations. There is no way to undo a forget yet.
- Conversations of a removed worktree belong to the repository that has the remote address written in them, also when
  Git left files in the folder. A lock on the folder itself, or on a repository that it was part of, comes first. When
  two or more repositories on this computer have that address, Akra cannot tell which one it is: the folder is added as
  a locked project, and the settings show the reason. The user can unlock it. If one of these repositories was forgotten
  before, the conversations are not collected. When no repository has the address, or a conversation has none, the
  folder is a project of its own.
- A lock stays when the folder of a repository is moved or renamed. For this, a lock by the user writes the small file
  `.git/akra-repository-id`, the same file that Akra writes when it opens a repository. Nothing is written for a project
  that Akra locked itself. Where the file cannot be written, and for a folder without Git, the lock is for that folder
  only. A copy of the whole folder is the same project. A new clone is another project.
- On Windows a copied folder takes the permissions of its new place, so other users may be able to change that file. Akra
  does not trust the file then, and also not when it has another owner or is not valid. Such a copy is not the same
  project: a folder that Akra sees for the first time is added as a locked project, and the settings show the reason. The
  user can unlock it. A copy of a forgotten repository does not appear.
- Limits: a ledger or index that cannot be read is an error (`project storage error`), not "off" or an empty list;
  the Gateway and conversations continue. The list needs the Codex server, and so do turning context on and
  the Claude Code answer while it is on. Without it they are refused with `project_list_unavailable` and change nothing.
  Just after a Gateway start, the list and turning on wait for it at most 5 seconds; a request to turn off in that time
  wins. Turning context off does not need it.
  Archived conversations and `codex exec` runs are not in the list.
  No text is read from the conversation of a Codex or Claude worker that builds a piece of an Akra work: that piece can
  carry text of another project. The first text of that worker starts with a fixed mark, and a fork keeps it. A worker
  that an older Akra started has no mark, so its conversation is read. Conversations of other parallel workers of Codex
  are read.
  A conversation that the Codex server cannot page (`thread/items/list`) is counted as failed.
  Text that another app, or a turn after its last client left, adds to a conversation that was already read is
  collected when a client opens that conversation again or when the Gateway starts again. Claude Code does not tell the
  Gateway about new text: it is collected at the next reading after a list, a question to Akra, a Codex turn, or a start.

## Working across projects

[Plan 65](../plan/65-borrowed-context.md) V3 lets the user ask for work in several repositories in one
message without opening a folder. Work across projects and the automatic work cycle both default to off.
Reading past conversations alone grants no permission to start work in another repository.
The Gateway checks the two files under `$AKRA_HOME/akra-work/` when it starts.

| Project Context | `many-projects-enabled` | `cycle-enabled` | Result |
| --- | --- | --- | --- |
| Off | Either | Either | Work stays in the open folder. |
| On | Absent | Either | V2 can borrow context. New work stays in the open folder. |
| On | Present | Absent | Akra assigns each part, plans it and splits it into chunks. Building stays off. |
| On | Present | Present | Each work can proceed through building, review and merge in its repository. |

The listener can see the mixed request. It handles locked projects separately. Each listening pass allows
up to four calls, including a second search, with up to 6,000 characters of instructions and data per call.
Akra checks each part against the original words. An uncertain part can stay open while an identified part
starts. Each worker gets the assigned goal, the decisions for that work and any context it is allowed to
borrow with its sources. The repository check distinguishes the local Git identity from the GitHub id and
checks the folder, remote and base branch before work leaves the Gateway.

- **정할 것** above the conversation lists decisions for the user. Selecting an item focuses its question.
  The overview groups work by project. Open a work item to read the full request and sheet.
  In multi-project mode, **기술 확인** keeps older code lookups available outside the decision count.
  The Gateway sends new implementation lookups through the existing exploration step. If the
  repository does not answer one, the builder must verify it within the existing settings and limits.
  A lookup does not grant permission, replenish a budget, or authorize a merge. Dot work still needs
  the selected room and repository grant. A deferred lookup does not mean a Dot accepted it.
  The tabs follow the projects in the conversation. A tab selects a sheet and its context. It leaves the
  target of the next message open. The waiting reason distinguishes a question, a busy slot and a disabled
  cycle. **아니, 그건 다른 프로젝트** stops the original work and creates a separate one. Earlier changes
  and pull requests remain with the original repository.
- Slots in the work ledger limit concurrent Codex work to three calls, local builds to two and dot work to
  three. The listener has its own call limit. Stopping work keeps a running local build's slot until the
  Gateway confirms its exit. A stopped dot can still be working remotely after its slot is released.
- The Gateway keeps the user's words. After a lock or forget, Desktop refreshes the tabs, questions and
  sheet. It hides a question based on a source that is no longer available, even if the source had no tab.
  A mixed acknowledgement is hidden as a whole when one of its assignments can no longer be verified.
  Locking or forgetting a project cannot recall text already sent.
- When a new multi-project reply includes a quoted record, the ledger saves the project generations
  behind the reply. If any of them is missing, locked or has changed, the reader hides the reply and
  its quotes. Forgetting a project and registering it again allows fresh quotes from the new generation.
  An old work card that refers to another project without a verifiable generation can be left out of
  the listener's input. The first write of these source generations upgrades the work ledger to schema 3.
  Older versions that only understand schemas 1 and 2 can no longer open that ledger.

You can answer a question from another project while keeping a particular project tab selected.

1. Select the project tab you want to keep in view.
2. In **Decisions** above the conversation, select a pending question from another project.
   Akra scrolls to the question and focuses it.
3. Choose an answer. The tab you selected in step 1 stays selected.

### Verification and limits

[The integration test](../../desktop/test/e2e/akra-many-projects.mjs) (#4648) uses hidden Desktop windows,
a Gateway started from the Rust test executable, SQLite and three temporary Git repositories. The model,
kernel worker, dot and GitHub responses are scripted. The test records their requests and effects, including
local Git commits. It checks independent progress, a race between two windows, reassignment, source locks,
forgetting, restarts and lost replies after saving, sending and merging.

Build Desktop with `npm run build` in `desktop/`. From the repository root, run
`cargo build --locked --bin akra-gateway` and `cargo test --locked --lib --no-run`. Set
`AKRA_GATEWAY_BIN` to the Gateway, `AKRA_WORK_GATEWAY_BIN` to the `akra_ade` test executable and
`AKRA_CODEX_ENTRY` to the Codex CLI JavaScript entry point. Use absolute paths. Run
`node desktop/test/e2e/akra-many-projects.mjs`. The three-repository case waits through two real
five-minute observation intervals. The CLI reads only synthetic conversation history.

The [real-model routing test](../validation/akra-v3-hear.md) (#4647) used synthetic requests. It passed
19 of 20 groups with three projects and 20 of 20 with 300. The first [V2 evaluation](../validation/akra-v2-verdict.md)
found 25 correct answers in 30 against a target of 28. Two answers had five incorrect citations in total.

The [V2 reassessment](../validation/akra-v2-reassessment.md) used different questions and scored 23 of 30.
All 21 citations supported part of an answer. For 10 of 18 factual answers, the visible quotes did not
support every claim. All six planning runs continued the original request. None filled a decision from
a previous plan, so the human correction rate could not be measured. The subsequent decision to enable
Codex context on new installations (#4788) did not change this result.
The end-to-end V3 evaluation (#4649) requires a passing V2 result and separate permission to use real repositories.

## Recovery and Limits

- Invalid or conflicting planning updates pause continuation and preserve review evidence.
- Store-backed claims allow official refresh and distributor recovery after restart; recovery does
  not hard-reset operator-owned integration history.
- Non-Git workspaces use planning authority but not the full Git worktree pool.
- One kernel can own a repository, including its linked worktrees. A conflicting lock blocks a
  new writer. Do not remove the lock file as a recovery step; stop the actual owner safely first.
- Planning detail authoring is manual; the `llm-assisted` editor path is disabled.
- Use [the terminal CLI checks](../validation/tui-r6-removal.md) to verify exit, output and no-input behavior.

## Code Entry

- Core: `src/core/`
- CLI: `src/adapter/inbound/cli.rs`
- Admin: `src/adapter/inbound/admin_api/`
- Telegram: `src/adapter/inbound/telegram_bot/`
- Gateway: `src/adapter/inbound/gateway/`, `crates/outbound/src/adapter/outbound/app_server/gateway_upstream.rs`
- Work context: `crates/domain/src/domain/work_context.rs`, `crates/services/src/application/service/work_context.rs`,
  `src/adapter/inbound/gateway/context.rs`, `desktop/src/renderer/work/threadDocuments.ts`
- Project context: `src/composition/project_context.rs`, `crates/services/src/application/service/project_context/`,
  `src/adapter/inbound/gateway/project_context.rs`, `src/adapter/inbound/cli/project.rs`
- MCP hub: `src/adapter/inbound/cli/mcp.rs`, `crates/services/src/application/service/mcp_hub.rs`,
  `crates/outbound/src/adapter/outbound/mcp_hub/`
- Desktop (in development, plan P2): `desktop/` — Electron shell that connects each window to `akra-gateway`;
  see `desktop/AGENTS.md`. The "Akra" side panel attaches to the repository kernel of the open thread's
  folder only while it is open, and shows threads with remaining work, auto-follow, parallel work, and the
  planning queue (`desktop/src/renderer/kernel/`). Kernel wire types and command effects are generated from
  `schema/akra-kernel-spec.json` with `npm run generate:kernel-protocol`. The shared kernel command sender
  adds a fresh UUID idempotency key to each mutation and leaves read commands keyless. It does not replay
  requests after disconnect. The panels send task, evidence, issue, delegation, and PR offer commands;
  conversation and approval actions use the app-server path.
  The browser panel has one line of controls above the page: back, forward, reload, the address, "즐겨찾기", and a menu.
  The menu opens and removes favorites and profiles, opens the page in the default browser, and starts a conversation
  whose AI controls the browser. Each profile has its own cookies. Another panel leaves the page open, with its profile. Removing a profile also clears its cookies and
  favorites, after a question; the last profile stays. A blank page lists the favorites. When a page
  cannot open or stops working, one line says why, with "다시 시도"; it goes away when the page is read again. The control state shows only
  on a blank page and in a conversation that controls the browser.
  The browser panel can start a new local browser conversation. It verifies 16
  thread-scoped MCP tools before opening the conversation. The embedded view supports
  navigation, bounded accessibility snapshots and refs, input, same-origin frames,
  waits, console/network diagnostics, and JPEG captures up to 1280 pixels with duplicate
  suppression. It does not expose arbitrary JavaScript or CDP commands. Human input,
  hiding the panel, and changing the selected thread pause control. Resume is explicit.
  `browser_handoff` waits for that resume. Cold sessions and remote threads are not
  silently attached. A private `akra-gateway desktop-browser-bridge` process owns
  authenticated registrations and removes their secret sidecars on shutdown. The
  renderer receives a sidecar path, not its token. Screenshots are not saved by default.
  Browser diagnostics and actions live in `desktop/src/main/browserAgent/`; the thin
  MCP executable lives in `desktop/src/browser-mcp/`.
  One registration carries tool bundles (`browser`, `ui`); the broker admits only their tools,
  and the MCP server is named `akra_desktop` (plan 36 AU3). The setting "AI 화면 조작" is off by
  default. When it is on, a new or reopened local conversation registers the `ui` bundle, and a browser
  conversation gets both bundles from one registration. `ui_snapshot` returns one window line
  (view, thread, side panel) and the allowed fields and buttons (AU4). A surface read cuts values that do not
  fit in 60,000 chars and marks the cut with a revision; `field` with `offset` and that revision reads the rest, and a
  value or edited item that changed meanwhile answers `stale`. An answer over 65,536 chars is `too_large`.
  `ui_open` opens a side panel or a position in it from an `akra:`
  reference; a thread reference answers `needs_user` and shows an open chip. Calls go to the
  window that shows the thread (the last focused one), else `not_visible`. Each conversation
  can turn it off. Reopening passes the claimed registration through `thread/resume.config`; remote
  conversations do not receive this local MCP even when remote writes are allowed. Main creates or
  reuses one registration per thread, and retains it while any window holds it. Failed or stale resumes
  release only their own provisional claim; settings changes cancel pending claims while keeping a
  successfully loaded conversation visible. Closing the original browser window does not revoke another
  window's UI claim or transfer browser control to that window.
  Per-conversation opt-out survives registration cleanup for the main process lifetime. The reopened
  conversation still shows its off toggle. Explicitly turning it on resumes to acquire this window's
  claim and MCP config, reusing another window's registration or creating one after its last owner left.
  During a new conversation's prepare-to-bind interval, main cannot yet associate its original registration
  with a thread ID. It skips only creation of another registration and opens the conversation normally.
  Reopen after the original bind completes to reuse that registration. An already bound registration can
  still be reused during this interval. An existing browser-only registration is not upgraded in place,
  and a stopped broker is not restarted automatically
  (`desktop/src/renderer/agentUi/`, `desktop/src/main/agentUiRelay.ts`).
  `ui_ask {message, schema}` (AU8) answers at once from main with an `ask_id`; the MCP server
  refuses a schema that the form code (`desktop/src/shared/elicitation.ts`) cannot draw. The
  conversation draws the ask card from that tool-call item, outside the approval prompt, so a
  reopened thread shows it without the MCP server. Submitting sends one user message
  `{"akra_answer":{"ask_id":…,"values":{…}}}` through the composer send path (a steer while a turn
  runs). A later user message with that `ask_id` marks the card answered
  (`desktop/src/shared/agentAnswer.ts`). When no window shows the thread, the sidebar marks it
  "AI 가 물음" until it is opened; that mark lives only in the window's memory.
  `ui_present {view}` (AU9) also answers at once from main, with a `view_id`. A view is declarative
  JSON (`desktop/src/shared/agentView.ts`): `title?` and parts `text` (Markdown, drawn without raw
  HTML or images), `table`, `list`, `fields` and `actions` (`reply` with an id, `open` with an
  `akra:` reference). The MCP server refuses unknown keys, oversize views and views it cannot draw;
  a wrong view in the history stays an ordinary tool step. The conversation draws the view in place
  of its tool-call item, so a reopened thread shows it without the MCP server. Only the latest view
  takes a reply; a reply sends one user message `{"akra_answer":{"view_id":…,"values":{"action":…}}}`.
  `ui_invoke {action}` (AU6) presses an allowed button. A `local` button runs at once and sends nothing; the first
  one is the kernel panel's skipped-tasks expander. A `commit` button is not pressed: the window highlights it with
  "AI 가 준비함" and the count of AI-filled fields on its surface, and answers `awaiting_user`. While it waits,
  `ui_fill` on that surface answers `armed`. A user change on the surface, a changed field value or edited item, or
  the user's press ends the preparation (`desktop/src/renderer/agentUi/invoke.ts`). The model's press is an
  `action_invoked` event with actor `agent`; the user's press of a prepared button is actor `user`.
  The thread composer is the surface `composer` (AU10): the field `message` and the `commit` button `send`. A
  model-filled `@` does not start the file search; the user's typing still does. The next-turn settings sit under
  `data-agent-deny`; image attachments, the viewing chip, reservation and interrupt are not exposed. A prepared
  button also binds the fields of surfaces nested inside its surface, so preparing `send` locks the attachment cards.
  Codex allows one writer process per thread. `thread/resume` takes the writer lock, and the app-server keeps it for one minute after
  the last client leaves. So Desktop opens a thread that this app-server has not loaded with `thread/read` and its history only: the
  Codex app and a terminal can still continue it, and its MCP servers do not start. Desktop resumes the thread when the user
  types, opens a next-turn setting, compacts, or sends, and when another client of this Gateway starts a turn in it (`hold` in
  `desktop/src/renderer/session/desktopSession.ts`). Until then the permission chip says "권한" and the context meter is absent.
  A long thread needs seconds for that. When the user sends and opens another thread meanwhile, Desktop still sends the message there and the
  open thread stays; it does not send attached files or an approved context, and gives the lock back. An input that is no longer on the
  screen tells its error with a notice that names the conversation; the text stays in its draft.
  When another Codex process (for example the Codex app) holds the lock, `thread/resume` fails with `already has an active writer`.
  The Codex app keeps the lock of every thread that it opened, also after the turn ends and the user goes to another thread, until the
  app closes (measured on 2026-12-28). Desktop then shows a lock card above the input. The text stays, and a send tries `thread/resume` again, as "다시 시도" does.
  When this computer has an app for `codex://` links, and the server uses the `CODEX_HOME` of this computer (not WSL or another
  profile), the card also has "Codex 앱에서 열기", and so has the menu of a local Codex
  thread: it opens `codex://threads/<id>`, the documented link of the Codex app. The link takes no text, so the card first copies the
  draft and the line comments as readable text for the person to paste; the draft stays here until "여기서 지우기" on that notice. Images are not copied. While a
  turn runs in the other process, the card takes the place of the input; the draft stays stored and returns when that turn ends.
  Line comments can be added meanwhile ("AI에게 피드백"); they show above the card, and "Codex 앱에서 열기" copies them.
  Desktop follows a thread that it only reads while it is on the screen: every 5 seconds it asks for the update time of
  the thread, and when that changed it reads the last two turns, or the newest page when more turns passed. The app-server reports a
  turn that another process runs as `interrupted` without a duration; Desktop draws it as running. A turn that a person stopped has a
  duration and shows as stopped. When such a turn ends, or the turn of a Claude terminal, Desktop reads the changes, the branch, and the
  PR of the folder again, as for its own turns (`useTurnEnds`): the person can look at both windows, so the window gets no focus event.
  A new last turn also counts as an end, because a short turn can start and end between two reads.
  The Codex app and a terminal run their own app-server, so no notification of their threads arrives here. Desktop reads the 100
  most recent threads from the state database when the window gets the focus, and every minute while the window is visible. New threads
  appear and changed threads move up. A thread that another program archived stays in the list until the next connection.
  Threads are ordered by `recencyAt` (the start of the last turn), as in the Codex app, and their age counts from it; a turn that this
  window sees also counts when it ends, and so does the last turn of a thread that another app changed in the last 10 minutes
  or that is on the screen. `updatedAt` is not used for this: the app-server sets it to now when a thread is only opened or
  renamed. The Claude host gives the time of the last words in the session file as `recencyAt`; `updatedAt` is the time of the file, which
  Claude Code also changes when a terminal opens or closes and for its recap.
  A pin of a Codex thread is the "Pinned" section that Codex keeps with its threads, so it is the same pin as in the Codex app. Desktop
  writes it with `thread/section/move`, which also works for a thread that another app-server holds, and reads it with the thread list.
  An older pin of this computer moves to Codex once. A thread that is in another section that the user made does not move, because a
  thread can be in one section only; that pin stays on this computer. The pins of an app-server without sections, and of Claude,
  also stay on this computer.
  The same read asks for the last turn of each listed thread that this app-server has not loaded and that changed in the last 10
  minutes. A turn that runs there marks the thread as running ("다른 앱에서 작업 중"), blocks its archive, and blocks checkout, reset,
  and pull in its worktree like a turn of Desktop. The mark can be up to a minute late. A turn that writes nothing for 10 minutes
  loses the mark. A marked thread that left the list is read on its own.
  Unread marks follow the durable read state of Codex (`readStates` of `thread/list`), which the Codex app shares: an answer that
  nobody read is unread here too, also after a restart, and reading it there removes the mark here. Reading it
  here removes the mark there: Desktop writes the state (`thread/readState/update`) through the second Gateway connection of the
  window, with the revision that the user saw, so Codex refuses it when a newer result arrived. An answer that ends while the window
  has no focus counts as read when the user comes back to the window. A mark that the user makes here ("읽지 않음으로 표시") is
  also written to Codex, and then reading the thread in the Codex app removes it here. When Codex cannot store it, the mark stays on
  this device only. Desktop also remembers the seen revision (`akra.desktop.readRevisions`, 500 threads) for a Codex that refuses the
  request, so the mark returns only with a new result.
  Desktop also keeps the marks themselves on this device (`akra.desktop.unread.codex` and `.claude`), so a mark that the user made
  and the marks of Claude threads stay after a restart. A Claude turn that ended while Akra was closed gets a mark only when it was long and its terminal is still open.
  Two windows share these marks, the pinned tools of the top bar, and the hosts that the user turned on: a change in one window
  shows in the other at once, and no window writes its old list over it. A window that shows a thread does not take the
  automatic mark of another window for it.
  A thread that does not open: the conversation shows the reason and "다시 시도", which opens it again in place. The top bar shows
  the thread name from the list while the history loads and after a failure.
  Lost Gateway connection: the composer stays writable, because the draft is on this device. Only sending is blocked until the
  connection is back, and the caret stays where it was. Desktop asks for a write of drafts, pins, and unread marks to the disk every five seconds, so an app that ends without closing loses less. A power failure has no guarantee.
  Thread list: each folder in the sidebar shows its 5 newest threads, or more when there are fewer than 4 folders (20 for one
  folder). The status list shows the 20 newest of "나머지". A thread that needs the user, is unread, is running, or is open
  shows even when it is older. "모두 보기 (N)" shows the rest. A thread whose turn starts or
  ends goes to the front; rows do not move and do not change their height while the pointer is over the list. A row shows its branch only when it is not
  the branch that most threads of the folder use; the tooltip always shows it. Pinned threads and the status groups show the folder name in the row. A pencil in a row says that its composer holds an unsent message, line comment, or image; the open thread has none.
  A folder whose threads are all pinned says so. A folder that the user folds
  stays folded after a restart. It still shows the open thread and the threads that need the user, are unread, or are running
  (`desktop/src/renderer/sidebar/Sidebar.tsx`).
  When the drive of the home folder or of the open thread has less than 5 GB left, one line at the end of the sidebar says how much is left.
  With more than 10 folders, the folders that were not used for 30 days are one row, "오래된 프로젝트 보기 (N)". A folder stays when one of
  its threads needs the user, is unread, is running, or is open.
  The Codex app makes a folder `Codex/<date>/<name>` for each chat without a project. The sidebar shows these chats as one
  folder "프로젝트 없음", and the new-thread screen does not offer their folders.
  When two folders in the list have the same name, the lists add the nearest folder above that tells them apart: `app` with "work" beside
  it in the sidebar, and `app (work)` in the rows, the top bar, the palette, "이어서 하기", "보관한 대화", and the fleet view.
  Archiving many threads: Ctrl (⌘) + click adds a thread to the choice or removes it, Shift + click takes the visible rows between, and
  "여러 개 고르기" in the menu of a thread starts a choice. A line below the list shows how many are chosen and archives them; threads
  with a running turn stay. Archiving the open thread goes to the new-thread screen. Another window that shows it closes its
  text and its composer and says why. The same place shows what was archived, and one "되돌리기" brings all of it back
  (`desktop/src/renderer/sidebar/threadChoice.ts`).
  Codex refuses to archive or restore a thread that another Codex app holds, also when no turn runs. Desktop then keeps the thread
  and tells the user to do it in that app or to close that app.
  Archived threads: the sidebar ends with the closed section "보관한 대화". Desktop reads it only when the user opens it
  (`thread/list` with `archived: true`, 30 threads for each page, "더 보기" for the next page). "되돌리기" sends the
  official `thread/unarchive`, puts the thread back in the list and opens it.
  "영구히 지우기" on the same line asks first and then sends the official `thread/delete`: Codex removes the record of the thread and
  of the agents that it started, and Desktop removes the unsent text. There is no undo. A thread that is not archived has no such button.
  Sent messages: a user message draws its images (a click shows one at the size of the window) and names its files with their lines, notes and
  the viewed location. The JSON that carries files to the model is not shown, also not in the thread title. A message of more
  than 20 lines or 2,000 characters shows its first 12 lines until the user clicks "모두 보기". A search in the conversation unfolds it.
  Enter and Shift + Enter go through every place in a turn and then to the next turn; the count shows both ("턴 1/3 · 2/4"). A place
  at the side of a wide table or of a long line of code comes into view.
  Questions from the model (`request_user_input_async`): the model asks and works on, so later steps push its question away. Desktop
  keeps each question without an answer above the composer, with its suggested answers and a field for a written one. The first
  suggestion is chosen; "답 보내기" sends the same text as the Codex CLI, as a steer while the turn runs. "나중에" folds the card. The card
  leaves when the answer is sent or a new turn starts. An answer from any Codex client shows as the answer and its question
  (`desktop/src/shared/questionReply.ts`). A question also gives an OS notice, and its thread keeps the "AI 가 물음" mark in the sidebar
  and on the fleet screen until there is an answer or a new turn. The mark lives in the window's memory.
  Messages from the Codex app: the app writes the attached files and the state of its browser before the words of the person
  (`## My request:`), and a scheduled job sends a `<heartbeat>` block. Desktop shows only the words, and the attached files as chips
  (`desktop/src/shared/appRequest.ts`). The titles, the question list, the search, and copying use the same text.
  The search covers the turns that Desktop has read. When older turns are not read yet, it says so, and Enter or
  "이전 턴에서 찾기" reads them page by page until the text is found. It looks in the requests and the answers. When the text
  is also in a command, a changed file name, or a tool call, the button "작업 과정 n턴" (or Enter, when no answer has the text)
  searches the work steps too and opens only the steps that have it. They stay open after the search closes. Command
  output is not searched.
  Desktop also reads the next older page when the user scrolls up near the first turn that it has read, and keeps the text
  in place. A picture that arrives late in a turn above the view does not move the text. When a panel, the sidebar, the window, the zoom, or
  the text size changes the layout, and when the user comes back from another conversation, the paragraph that the user reads
  stays where it was, and the end of the conversation stays in view (`desktop/src/renderer/conversation/readingPlace.ts`). A message of more than 256 MB closes the connection. When the connection closes while Desktop reads a thread,
  Desktop reads only the request and the answer of each turn, says so above the conversation, and offers "모두 읽기". After
  repeated closes it stops and shows the reason. After a failed read, only the button "이전 턴 더 보기" reads again. When all turns are read,
  "대화의 처음입니다." takes the place of the button.
  The right-click menu of a command, also on its folded line, copies the whole command without the `$` sign, or its output.
  The right-click menu of a changed file copies its path, in a conversation and in the changes panel.
  Long lines wrap, as in a terminal. A long command or output scrolls inside its box. "모두 보기 · n줄" makes the box as tall as the text, and the visible lines stay in place.
  Finished turns: when the model marked its answer (`phase: "final_answer"`), Desktop folds the work between the question and
  the answer into one line with the number of commands and failures. A click or a search opens it. It stays open when the turn
  ends while the user reads above, and when the setting "대화 보기 수준" is "자세히". A turn without a marked answer, and a turn that runs, failed
  or was stopped, shows all its work. "복사" below a turn leaves out the text that the model marked as `commentary`.
  Opening a thread: a thread whose turn ended while the user did not look at it opens at the start of its last answer, and so does
  a click on the notification of a finished turn. When whole turns are new, it opens at the line "새 내용". A thread that the user has
  read opens at the place where the user left it.
  Questions in a conversation: with two or more questions, one line above the conversation shows the question of the answer at the
  top of the view. A click goes to that question. "질문 목록" lists the first line of every question that was read, with its age;
  a click goes there, and "이전 질문 더 보기" reads older turns (`desktop/src/renderer/conversation/QuestionBar.tsx`).
  `Alt+↑` and `Alt+↓` (`⌥` on macOS), or the two buttons of the line, go to the previous and the next question, also from the input. In the
  middle of an answer `Alt+↑` first goes to the question of that answer; after the last question `Alt+↓` goes to the end.
  A date line stands where the day changes between two turns, and above the first turn that was read when that turn is not from today.
  Below a finished answer, the time when it ended follows the duration (`desktop/src/renderer/conversation/turnTime.ts`).
  `PageUp` and `PageDown` in the input scroll the conversation by nearly one view. A draft that scrolls inside the input keeps these keys.
  Outside an input, `Cmd/Ctrl+A` selects the text that was pressed last (a message, a code block, one side of a diff, an open
  document), and a second press selects the text around it. A list or a panel without such text selects nothing.
  A code block has "줄 바꿈" next to "복사".
  Removing a code feedback, an image, a reservation without files, or a saved view shows "되돌리기" in the notice for ten seconds. It puts the item back at its
  place. A reservation that comes back after its turn ended waits for "예약 계속".
  Two `Esc` keys within three seconds stop the running turn, from the input or from the conversation. After the first one the stop button says "Esc 한 번 더". An `Esc` that closes a list, the
  find bar, or a dialog does not count.
  While a turn runs, Enter adds the draft to it. "끝나면 보내기" or `Ctrl/⌘+Enter` puts the draft in "다음 턴 예약", which starts
  a new turn when the current one ends. On an idle thread both keys send. Reservations go on while the user reads another thread or host; when one stops there, a notice names the thread and the reason. Reservations with attached files or comments pause when the user opens another thread. A reservation keeps the images of the draft; one whose result is unknown can go back to the draft ("입력 다시 쓰기"). When the server refuses one before it runs, the row stays and the list shows the reason; "예약 계속" sends it again. A draft with a viewing location, or with both images and files, cannot be reserved.
  Turns that end without an answer: a failed or stopped turn says why and what to do next in Korean, with the text of the
  server below it (`desktop/src/renderer/conversation/turnEnding.ts`; an error of an unclear kind shows only the server text).
  When the Codex account used up its limit, the last turn names the time when it opens again. Desktop reads the limits again at each reset, so the line in the sidebar
  does not keep the old use. When the server still gives the old window, Desktop asks again each minute for ten minutes. A notice says that a used-up limit is open again only when the
  server allows ordinary use for the same account (`desktop/src/renderer/session/accountLimits.ts`).
  When the account has a usage limit reset, that turn and the sidebar line offer it (`account/rateLimitResetCredit/consume`, `desktop/src/renderer/views/LimitResetButton.tsx`). Desktop asks
  first, because a used reset does not come back. Right before the request Desktop reads the limits again, and sends nothing when the account changed or the limit is open. After a lost answer it reads them once more.
  The last turn also offers "이어서 하기" and "입력 다시 쓰기". Both put text in the draft and send nothing; the second puts back the images too, up to the limit of 4. A ChatGPT turn says whether ChatGPT got the message and what to do; one that was not sent offers only "입력 다시 쓰기". While app-server
  retries a lost request (`error` with `willRetry`), the running turn shows "서버에 다시 연결하는 중".
  A message sent to a running turn: app-server records it when the model reads it. Until then the conversation shows it with a
  dashed line (`clientUserMessageId` finds the recorded one, `desktop/src/renderer/conversation/steers.ts`). If the turn ends
  first, "입력 다시 쓰기" puts it back in the draft. This window keeps it in memory only.
  First run: the new-thread screen shows the list "시작하기 전에" with the state of the Gateway, Codex, the Codex login and the
  work folder. The list appears only when the Gateway or Codex does not answer, when Codex has no login, or when there is
  neither a thread nor a chosen folder. Desktop reads the login with `account/read` (`refreshToken: false`). "로그인" sends the
  official `account/login/start` and opens only an `https://auth.openai.com` address in the default browser. Desktop does not
  receive or store a token (`desktop/src/renderer/session/startChecks.ts`, `codexLogin.ts`).
  The last failed turn offers the same login when the server refused it (`unauthorized` or HTTP 401) and Codex has no login or a
  ChatGPT login. A server answer of 429 or 5xx is named as such; only a request without an answer is called a network problem.
  When Codex cannot read `config.toml`, it refuses every request that opens or starts a thread. Desktop then shows a banner with the file,
  the line and the reason of Codex, "파일 열기" and "다시 확인". `configWarning` only starts the check, because app-server repeats the
  warning of its own start on each connection. The answer of `experimentalFeature/list` tells the present file and line. Desktop asks
  again when the person comes back to the window (`desktop/src/renderer/session/configProblem.ts`).
  Conversation fork (#2625, first slice): the writer-lock card and the top bar of a normal local thread both show "대화 분기".
  The lock card explains that the fork shares the original working directory, and a fork from it moves the unsent text and images to
  the fork. Line comments move as text (place, code, comment), because an attachment belongs to its thread. Both send one official `thread/fork` through the existing
  Gateway path with `lastTurnId` pinned to the newest finished turn (completed, interrupted, or failed) read just
  before the request, `excludeTurns: true`, and `ephemeral: false`. A turn that is still running is not copied.
  "여기서 분기" in the conversation menu pins `lastTurnId` to the finished turn under the pointer. "고쳐서 분기" on a question
  (on hover and in the menu) pins the turn before it and puts the text and the images of the question in the draft of the new
  thread. It sends nothing, and files that later turns changed stay changed. The first question that was read has no such button.
  The source gets only `thread/read` and `thread/turns/list`: no resume, turn, or unsubscribe. No prompt is sent
  after the fork. The fork opens only when the user is still on the source screen (navigation revision check);
  otherwise it is only added to the sidebar and the subscription that `thread/fork` made is ended. Repeated clicks
  share one request. When the connection drops during the request, or no response comes within 20 seconds
  (`FORK_RESPONSE_TIMEOUT_MS`), the result is unknown: Desktop does not retry, tells the user to look for a fork in
  the sidebar, and asks before a new fork. Each unresolved attempt has its own opaque durable marker;
  a later success or refusal resolves only that attempt. A generic internal/server error is also uncertain.
  The approved set of unresolved attempts is checked again immediately before dispatch, after preflight reads.
  Web Locks serializes admission between supported renderers sharing the same origin; without it the recheck
  is best effort, not a cross-window or external-client exactly-once guarantee. Unavailable marker storage
  prevents a new request. Reload preserves earlier unresolved markers, including the legacy single marker.
  A success that comes after the 20 seconds resolves its own marker and only adds the fork to the
  sidebar; it does not change the screen. Desktop does not look up fork candidates with `thread/list`, because
  `thread/list` does not return `forkedFromId`. A fork is a conversation copy, not a Git worktree: it uses the same working folder,
  so two conversations that edit files at the same time can conflict. The fork shows this warning and an
  "원본 열기" button. Remote, temporary, sub-agent, dot, and browser conversations (browser tool calls in the loaded
  turns) are refused with a reason. The sidebar "분기" badge and the warning use server-confirmed `forkedFromId`.
  When a conversation is opened again after reconnecting or restarting, `thread/resume` or `thread/read` restores
  its origin even when `thread/list` omitted it. Later list results do not erase that origin or overwrite newer
  sidebar titles and status. Forks not yet reopened remain unmarked if the list omits their origin; Desktop does
  not scan every conversation or guess lineage. The Gateway treats a successful `thread/fork` like `thread/start` for the storage-share conversation
  (`src/adapter/inbound/gateway/storage_context.rs`), so an opened fork can share storage evidence. After a fork
  that was only listed, the source must be opened again before it can share. Model, approval, sandbox, and MCP settings are those that app-server gives a normal fork; Desktop
  sends no overrides.
  Proposed, not implemented: fork into a separate Git worktree (#2481 A07),
  lineage after restart, remote/dot/browser forks, and fork candidate lookup after an unknown result.
- In the main Desktop window, **Tunnel** reads the installed runtime and control-plane connection independently.
  It says two conclusions first, each with the next step: whether this PC's tools are connected, and whether work can be handed
  to ChatGPT. The separate states and the time of the read are under **자세한 상태**. While it reads again the last state stays;
  a failed read shows no old state. After **Tunnel 시작** it reads again 3 seconds after each read until the connection is up, for at most one minute
  (`desktop/src/renderer/work/tunnelVerdict.ts`).
  When delegation is enabled and the repository kernel is attached, the same panel can read the reported ChatGPT account status.
  **이미지 작업 보기** shows the current local user's persisted Tunnel image worker records across repositories.
  Selecting a validated result reads its hash-checked PNG, JPEG, or WebP cache. Refreshing only reads saved state.
  Starting new image requests and controlling the Tunnel connection remain in Tunnel.
- Open **설정 → 연결 → ChatGPT 위임** to enable or disable the Desktop chat driver.
  The Tunnel panel's **ChatGPT 위임 설정** button opens the settings at that group. New profiles default to off.
  Enabling asks for confirmation in a native dialog and saves the choice before registering the driver.
  Settings live in `userData/delegated-chat-settings.json` as `{ "version": 1, "enabled": false }`.
  Only when that file is absent does `AKRA_DESKTOP_DELEGATED_CHAT=1` migrate the previous opt-in once;
  the environment never overrides a saved off choice. Unreadable, malformed or unwritable settings do not enable the driver.
  All main windows share one setting and one driver. Blueprint, hidden windows, development renderers, inspector
  and remote debugging keep their existing execution restrictions.
  The shared runtime status API checks the installed manifest, entry checksum and required installed core files
  using the pinned core's compatible schemas. The driver runs only with a `ready` installation; repair missing or
  invalid installation in the Tunnel launcher, then use **다시 연결**. Installation, control-plane connection,
  login/account status, manual login and another frontend's host lease remain separate readiness states.
  A `ready` installation can still have a disconnected tunnel.
  Disabling immediately blocks new sends and closes the driver, its page and reverse connection before releasing its host lease.
  Re-enabling waits for that shutdown. Jobs already sent keep their durable delivery state; toggling does not resend them.
  If saving off fails, the current process remains off and **끄기 다시 저장** retries persistence. The warning explains
  that a previous on choice can return after restarting until saving succeeds.
  A failed shutdown or host-lease release reports `stop_failed` and requires restarting the app; it does not
  replace an old runtime whose shutdown could not be confirmed.
  In the work panel, open **ChatGPT 위임**, enter a text instruction, and select **텍스트 위임**.
  An instruction that was not submitted stays with its target for that working folder, also when another panel or thread opens.
  The upper half lists the jobs: the ones that wait for you first, each with the start of its instruction.
  The lower half shows the selected job, or the form for a new one (**새 위임**). The two halves scroll apart.
  A job shows its status and its result as Markdown; **기록 정보** holds its id, attempts, fallbacks and observations.
  **대화에 인용** puts the result in the draft of the open conversation, and **결과 복사** copies it.
  The panel reads the ledger again when the kernel reports a change, so a finished job appears without **새로 고침**.
  Changes that arrive during a read cause one more read. The backend check starts a Codex process, so it runs only
  when the panel opens, on **새로 고침**, and after the login window closes.
  **위임 취소** cancels an active item. The status line opens by itself when a backend needs you;
  it holds **ChatGPT 로그인 열기**, which opens the dedicated login view.
  Desktop reports when the connected Gateway does not support delegation.
  Select a conversation to continue it under the matching ChatGPT account. The panel shows
  backend status and jobs waiting for your action. A retry creates a new job for an eligible item.
  `akra kernel delegation wait <id> --json` waits up to ten seconds for a change.
  Use `akra kernel delegation result <id> --json` to read the stored result.
- Repository delegation policy controls backend order, concurrency, daily limits and the deadline.
  The ledger records attempts and observations across restarts. An unknown delivery outcome
  requires attention before another send. The Codex backend uses an isolated read-only thread.
  It uses the Codex login of the user who runs the Gateway, the same login as the Codex app.
  Sign in to Codex with ChatGPT to enable subscription access for delegated threads.
  Akra reads MCP server names from the user's config before spawning the app-server and disables
  them by name. An unexpected effective server, tool feature, or non-official OpenAI endpoint
  blocks delegation. Only the user's global AGENTS.md / AGENTS.override.md may appear as
  instruction sources. Akra does not copy credentials or explicitly refresh tokens; stock Codex
  may maintain its shared authentication state. Concurrent refresh with the Codex app is not
  guaranteed by Akra.
  For opt-in PR review, see [Configure defensive pull request review](pr-review-backend.md).
- dot delegation (`dot_room`, plan 43) sends a job to the user's dot instead of a Codex thread. To turn it on:
  - The user's `$AKRA_HOME/delegation.toml` sets `[backend.dot_room] enabled = true` with the dot id, the one
    allowed workspace, and the subagent model and effort. Its `[feature.manual] route` must include `dot_room`
    (the default route has only the ChatGPT chat backend); the order of that list is the backend order.
  - The repository's `.akra/delegation.toml` also sets `[backend.dot_room] enabled = true`.
  - The cloud dots client is on (`$AKRA_HOME/dots/cloud-enabled` or `AKRA_DOTS_CLOUD=1`).
  In a Desktop conversation of that workspace, **dot 에 보내기 ▾** beside the send button opens a small window
  (plan 45 variant B). It sends the composer text, and only that text, as a job envelope to the dot's message room:
  no earlier conversation and no attachments. The window shows the policy's model and effort choices (a list with one
  value is not shown) and the reason when the dot cannot take work; its button is **줄에 세우기** while another dot job
  of the conversation is not finished. An accepted job clears the composer; a refused one keeps the text and shows
  the reason. The send carries the dot route version that Desktop saw (`expected_dot_target`). The envelope asks the dot to split the work across its own parallel subagents with the
  policy's model and effort and to reply to the envelope. Akra cannot see the subagents; it observes only the
  replies. Akra's ledger runs one dot job at a time. There is no dot-only daily limit, but the shared daily
  submit budget of the delegation policy (`max_started_per_day`, default 20 per UTC day) still applies.
  The job finishes on its own when the dot room thread's live turn ends as `completed`, if that turn started
  after the envelope and replied to it. The result is every dot reply to the envelope, in order, including the
  short acknowledgement. A message from anyone else after the envelope holds the job for a person
  (`dot_other_message`). A thread attachment on a dot reply holds it as a Codex cloud session
  (`dot_opened_codex`). Without a finished turn the job expires at its deadline (default 30 minutes, set by the
  feature's `deadline`). Akra cannot stop the dot's work, and it never resends on its own. After an expired job,
  check in the dot room whether the dot finished it; send it again only when the job offers **다시 맡기기**
  (a job with an unknown delivery outcome cannot be retried). Dot jobs are not put into the Codex conversation.
  The line above the composer counts the conversation's dot jobs (for example `dot 일 2 · 진행 1 · 결과 1`), and
  **dot 일 보기** opens the right panel **dot 일**; the panel also opens when the conversation sends its first job. The
  panel lists the conversation's jobs, oldest first, with the state, the chosen values, the sent text, the time, the
  result, and the change that Akra saw in the selected Codex usage bucket, which is display only. A job sent by a
  Codex turn shows **Codex 가 보냄**. **Codex 에 넘기기** quotes the result into the composer. **취소 (보내지 않음)**
  shows only on a job that was not sent and cancels with `only_if_not_sent`; when the sending started first, the panel
  says so and keeps the job. Desktop reads the list again on the `delegations` event.
  A Codex turn that Akra runs gets `AKRA_HOME` in its shell (`shell_environment_policy.set`), and, when an `akra`
  executable sits beside the running Akra process (for example `target/debug` after `npm run dev`, which now builds
  both `akra-gateway` and `akra`), that folder comes first on `PATH`. The installed Desktop package ships `akra`
  beside `akra-gateway` in its `resources/bin` folder, so the bundled Gateway does the same.
  The user policy may also list the values a sender can choose (plan 45 §5.1): `subagent_models` and
  `subagent_efforts` under `[backend.dot_room]`. Each list must contain the default. `submit_delegation` with
  `backend: dot_room` accepts `dot_settings: {model?, effort?}`; an empty field is the default, and a value that is
  not in the list is refused (`dot_settings_not_allowed`). The job records the values it uses
  (`Delegation.dot_settings`) and a retry keeps them. A change of the lists does not hold jobs in line; a job whose
  value was removed from the list waits for a person (`dot_binding_changed`) and is not sent. `dot_backend` and
  `delegation_backends` give the lists as `dot_room.choices`, and Desktop's send window shows them.
  Each job also carries the first 200 characters of its text (`instruction_preview`) and the backend kind chosen at
  submit (`requested_backend`, present before the first attempt). The `delegations` query takes optional
  `source_thread_id`, `backend`, and `before_id` (the id of the last job of the previous page; pages follow the
  ledger order, not the clock); the ledger filters first and then returns the newest 100.
  `dot_backend` also gives `dot_room.target_version`, an opaque version of the dot route that the policy binds now.
  A sender may return it as `expected_dot_target`; when the route changed, nothing is stored and the submit fails
  with `dot_target_changed`. `cancel_delegation` with `only_if_not_sent: true` cancels only a job that was not sent
  (in line, or held before sending). When the sending started first, the job is not cancelled and the answer carries
  it with `refused: already_sent`.
  A Codex turn that Akra runs can send a dot job with `akra kernel delegation submit_delegation --backend dot_room`.
  When the command has no `source_thread_id` and the environment has `CODEX_THREAD_ID`, the CLI binds the job to that
  thread and marks it `origin: agent_turn`; the generated kernel skill tells the turn to report the accepted job and
  end the turn. `origin` is display only. A sandbox that blocks the Gateway socket makes the command fail as unavailable.
  A client attached to the kernel receives a `delegations` event (`akra/kernel/event`) within about one second after
  any sender creates a job or changes its state; the event carries only the ledger revision, and the client reads
  `delegations` again.
- Attention has two independent authorities. The repository kernel owns unresolved demands and
  their revisions. A local Desktop profile owns explicit read/unread, snooze and pin choices for
  `(kernel, item ID, revision)`. A new revision starts unread. Viewing a hidden window, losing a
  query or receiving a notification does not mark anything read. Those choices are shared between
  windows of that profile and survive a restart; they do not sync to another device. They never
  acknowledge a demand, remove its history, or suspend the task.
- In the contrast themes of Windows (`forced-colors`) the state dots and the chosen rows, tabs, and buttons use the system colors, and a diff keeps the
  colors of the app.
- Desktop basics (plan 26 U1, #2626): zoom is per area. The window page stays at 100%; the renderer applies
  CSS `zoom` to each body view (home, fleet, thread, remote), the sidebar, the top bar, each right-panel tab,
  the dot dock, the dot window, and the ChatGPT dock. The terminal multiplies its font size, and the browser
  panel's web page has its own factor (`browser-page`). The view menu and `Cmd/Ctrl` `+` `-` `0` change the
  focused area (the current body view when focus is elsewhere); `Cmd/Ctrl` + wheel and pinch change the area
  under the pointer. A menu has the zoom of the button that opens it. The sidebar and the top bar change only from the settings dialog. The factors are saved
  with the main window's size and position in `userData/window-state.json` (`zooms`); an old single `zoom`
  moves to the body views once. The command "새 기능" lists the Desktop features of the last 30 days. The build reads them from the
  `feat(desktop)` commit titles, so a build without Git history has an empty list. The first start of a build with newer features says so once. A saved window that the displays now show only partly opens moved and shrunk into the display it overlaps most. The macOS window buttons follow only the top bar factor. On macOS the main window has an inset title
  bar. A right-click menu gives the edit commands, spelling suggestions, "링크 복사", and "이미지 복사" in the app window and
  the browser panel. The Korean screen checks the spelling only of texts for other people (commit message, pull request, issue, blog draft), because the
  Korean dictionary refuses common developer words. The window title names the open conversation and its folder ("대화 - 폴더 - Akra ADE"), so the taskbar and
  the window switcher tell several windows apart. Each window keeps a navigation history of views and opened threads (top-bar buttons,
  `Cmd/Ctrl` `[` `]`, `Alt+←` / `Alt+→` except on macOS, mouse back and forward buttons; a deleted thread is skipped). `F2` renames the
  focused thread of the sidebar, or the open one. `F3` / `Shift+F3` go to the next / previous match of the open find bar, and open it when it is closed. `Cmd/Ctrl+L` goes to the input from any panel
  and restores a maximized panel; in the terminal on Windows and Linux the key stays with the shell. `Cmd/Ctrl+W` closes the open dialog,
  then the right panel, and the window only when neither is open. In the page of the browser panel `F5` reads it again and
  `Alt+←` / `Alt+→` go back and forward (not on macOS). In the input, `Cmd/Ctrl+Z` also takes
  back text that a button or a candidate put there (a quote, a file path, feedback), and `Cmd/Ctrl+Shift+Z` puts it in again. In the right panel `Cmd/Ctrl+F` goes to the search field of that panel, when it has one. Elsewhere `Cmd/Ctrl+F` finds text
  in the user and agent messages of the open thread, turn by turn. Messages and code blocks have copy buttons.
  "대화 전체 복사" in the right-click menu of a conversation copies all questions and answers as Markdown, without the commands and the thoughts;
  it reads the earlier turns first, and copies nothing when it cannot read them all. A conversation that was read only as a summary
  is copied with a notice that messages sent during a turn are missing.
  In the terminal, `Ctrl+C` on Windows copies the selection when there is one and interrupts otherwise; `Ctrl+V` pastes.
  A shell such as PowerShell runs each pasted line at once, so a paste of several lines asks first and shows them; one line is pasted without its line end.
  `Ctrl+J` and ``Ctrl+` `` hide the terminal also when it has the focus. `Ctrl`+click (`⌘`+click on macOS)
  opens a web address in the output, or a link that a program sent, in the default browser; the pointer on it shows the address. It also opens a file of the output, such as `src/a.ts:12`, at that
  line in the chosen editor: a path from the folder where the terminal started, or the only file of that repository with this ending. In a tab that this app opened for a Claude conversation, `Ctrl+J` and `Shift+Enter` are the new line of Claude Code.
  `Ctrl+Shift+C` and `Ctrl+Shift+V` do the same on Windows and Linux. `Ctrl+Shift+F` (`⌘F` on macOS) or the magnifier finds a text in the
  whole output with its scrollback: it starts at the nearest place and selects it; `Ctrl+F` stays with the shell. **고른 출력을 대화에 넣기** adds the selected
  output to the draft of the open thread as a code block; it does not send.
  In an empty composer the arrow keys recall sent prompts (kept in the window's local storage). While the
  window is not focused, a finished or failed turn and a new approval request raise an OS notification that
  names the thread and opens it on click. The taskbar overlay (Windows) or Dock badge (macOS)
  counts unresolved kernel attention from repositories with a current report in an open main window.
  Windows attached to the same kernel count once. Failed reads and closed windows withdraw their
  report; pin and snooze do not change the count. Only the focused native window shows a grouped
  toast for new demands. `Cmd/Ctrl+Y` goes to the next demand in the fleet order: it visits the threads
  of every repository, then opens fleet when a demand without a thread is left (an issue decision, a task,
  a pull request, or a goal), and then visits the unread threads, the newest first. It skips snoozed items and does not report "no demand" before every repository
  answered. Home and the sidebar status groups read the same items
  (`desktop/src/main/windowState.ts`, `desktop/src/main/contextMenuItems.ts`,
  `desktop/src/renderer/session/navHistory.ts`, `desktop/src/renderer/conversation/find.ts`,
  `desktop/src/renderer/session/attention.ts`).
- A short notice at the top right stays for a time that depends on its length (2.8 to 30 seconds). The time counts only while the window has the focus,
  so a push that fails while the user works in another window can still be read. "알림 닫기" closes a notice, and at most five are shown.
- Fleet is one list of what the user must do in every listed workspace folder (plan 53). It joins kernel attention,
  unanswered approvals and questions, failed turns, and ChatGPT goals that need the user, in three groups. When Claude Code
  is on, its conversations count too, also those that wait in a terminal; their folder is followed by "Claude", and Fleet says so when it could not read them. The groups:
  "답을 기다리는 일" (work stands still until an answer), "확인할 결과" (failed or unconfirmed), and "제안". Chips filter the
  whole page by repository. Below it are unread and running threads; other threads stay in the sidebar. Folders that are not
  attached are read through `akra/kernel/fleet_attention` on connection, when fleet opens, every minute while the
  window is visible, and on **새로 고침**, which also reads the attached kernel again. The Gateway reads only
  existing kernels: it does not attach, create a repository identity or start a kernel. Folders that share a kernel
  count once. For a kernel that stopped, the Gateway answers from the repository's stores, unless they hold an unfinished
  planning task, an invalid plan, a PR validation record or an open issue decision, which only a running kernel can judge, or another
  live process may run the kernel. Such a folder, and one that cannot be
  read, is listed as unknown with **연결**, never as empty. A folder where no kernel ever ran (it is gone, its repository has no Akra identity, or it is outside Git and has no Akra runtime folder) has nothing that waits and is not listed.
  An offer to register a PR counts only until it ends.
  An approval row shows the command and reason and is answered in place. Failure details and the PR registration
  decision work only for the attached repository; a row of another repository offers to connect first. Opening an item
  selects that workspace and checks the kernel, item ID and revision against the attached kernel before navigating.
  Pin and "1시간 미루기" are in the row menu, stay kernel-scoped on this device, and send no answer: a snoozed item moves
  to "미룬 일 N". The sidebar badge shows the same number as "할 일 N개": every repository, without snoozed items. A task opens its exact ID; a decision opens its issue coordinate. The PR link shows
  the requested PR number and reports when the current validation record no longer matches it.
  (`desktop/src/renderer/kernel/fleetFeed.ts`, `desktop/src/renderer/kernel/fleetDemands.ts`, `desktop/src/renderer/views/Fleet.tsx`)
- Desktop settings (plan 26 U2): the settings dialog opens from the app menu ("설정…", `Cmd/Ctrl+,`), the
  sidebar footer, and the command palette. It fills the app window (plan 52). The contents on the left list five groups
  ("화면", "대화와 AI", "연결", "알림과 전원", "확장") and follow the scroll; all groups are in one scrolling page. "확장 관리" in the
  tool menu opens it at "확장". Each setting shows one sentence, with cost and permission warnings; "자세히" shows the rest.
  It has a search field that looks in every group, and these settings: theme (it follows the operating system until the user picks one, and "시스템" goes back; the window background, the title bar, the native menus, and the pages of the browser panel follow the same choice), zoom per area, font size
  for the UI, the conversation, code and diffs, and the terminal (10–24 px, icons grow with the UI text up to 1.4 times); OS notifications (off, only when
  no app window has focus, always) and their sound; sleep prevention (off, only while a turn runs, also one in the Codex app or in a Claude terminal, always);
  the editor that opens files.
  main validates the values, saves them in `userData/app-settings.json`, and sends them to every window.
  If this file or `browser-settings.json` cannot be read, the app uses the defaults, and the next save first renames
  the old file to `<name>.corrupt-<time>` (`desktop/src/main/unreadableSettings.ts`).
  Sleep prevention uses Electron `powerSaveBlocker` (`prevent-app-suspension`); each main window reports if it
  has a running turn. For dot replies only "off" applies; Desktop still decides by itself when a dot reply is
  worth a notification. The default mode is "only when no app window has focus"
  (`desktop/src/shared/settings.ts`, `desktop/src/main/appSettings.ts`,
  `desktop/src/renderer/views/SettingsDialog.tsx`).
  The "업무" side panel opens on the source used last. Its "GitHub" view groups the user's open PRs by repository, the repository of the shown folder first,
  and tells the age of each one. It leaves out archived repositories. The GitHub, Projects, and Jira views keep the last list and the scroll place while they read, after a failed read, and when the user comes back from an issue editor or another tab (`desktop/src/renderer/work/useLastRead.ts`). Review requests come before the PRs when there are any. The view hands off a PR with failed CI checks or
  unresolved review threads, and for the reviews and comments that people wrote after the last commit ("새 댓글"): the composer of a new thread gets the failed check names and links and the comments,
  and the folder that has the PR's branch checked out. Without such a folder it starts in a folder whose `origin` is the PR's repository, and the text says
  that the branch is not there. When the branch is in the isolated space of another thread, the view opens the changes panel of that thread instead
  (`desktop/src/main/githubService.ts`).
  The "Notion" view of the "업무" side panel reads the `notion` server of the
  MCP hub through `akra/mcp/*`: recently viewed pages, search, open in the browser (https Notion hosts
  only), and hand-off that fills the new-thread screen's composer with the page (`desktop/src/renderer/work/`).
  The "Linear" view reads the latest 30 assigned, incomplete issues through Linear's
  GraphQL API. Gateway validates and stores the personal key through the native provider
  credential authority; Desktop receives only connection metadata. Team/project IDs and the active-cycle filter
  operate on that cached list. Open and refresh fetch data; filters do not. The filters stay in the memory of the window for the same connection.
  Hand-off reads the description and ten newest comments, preserves the issue URL
  and suggested branch name, and fills a draft capped at 20,000 characters.
  It uses the visible local thread's folder or asks for one; cancellation preserves
  the draft. It does not create a thread, branch or turn. Linear issue URLs are also
  recognized as related documents. Gateway checks `updatedAt` by canonical workspace/issue
  key (#2829) through a fixed, bounded GraphQL query; missing credentials skip the check
  without using its failure budget, and stale credential revisions cannot publish a version.
  A changed response displays the existing per-thread "바뀜" mark until read.
  No reverse Desktop version request or credential transfer is used
  (`crates/services/src/application/service/provider_work.rs`, `desktop/src/renderer/work/LinearPanel.tsx`,
  `crates/domain/src/domain/work_context.rs`).
  The "Projects" view reads one GitHub Project (`owner/number` or its address, kept in the renderer's local
  storage) with `gh api graphql` (`ProjectV2`, `read:project` scope, at most 500 items). It shows the open
  issues, pull requests, and drafts grouped by the Status field and counts the closed ones. The repository
  filter starts at the `origin` of the open thread's folder. Every hand-off to the new-thread screen adds its text after a
  prompt that is already typed there. Hand-off of an issue fills the composer with the
  shared copy of the issue title and body and a `Closes owner/name#N` request, and picks the first workspace
  folder whose `origin` is the issue's repository; without one, sending asks for a folder. Comments are not
  included. The shared copy comes from the Gateway method `akra/issue/handoffCopy` (params
  `{ owner, repository, number, cwd? }`, result `{ sharedCopy: { title, body } }`, `local` host only, #2428):
  the Gateway reads the issue with `gh`, finds known secret shapes (token prefixes, `Bearer` values, URL
  credentials, `key=value` secrets, PEM private keys), and applies the AI hand-off issue policy. The raw
  remote text does not reach the renderer. An unreadable policy or a span that needs user confirmation
  refuses the hand-off. Names and paths are not detected. With a project folder, the service reads the
  latest confirmed publication or creation approval from the canonical workspace journals; an edited,
  uncertain, or unreadable approved state refuses hand-off. Without a project approval history, or
  without a folder, manual reading uses the current applicable AI policy and grants no automatic
  execution authority. See [the approved-copy contract and evidence](../validation/issue-handoff-approved-copy.md)
  (`desktop/src/renderer/work/githubProjects.ts`, `desktop/src/renderer/work/GitHubProjectPanel.tsx`,
  `src/adapter/inbound/gateway/issue.rs`, `crates/services/src/application/service/issue_handoff.rs`).
  "새 이슈" in the GitHub and Projects views writes one GitHub issue in two steps (plan 55). The first step has the
  title and one field for each required template input and required section; an empty required field is named in
  place. The second step shows the exact shared copy, a one-line automation forecast that expands to the expected
  labels and gates, and "이 내용으로 이슈 만들기". That button is the approval: it sends the approval value of the copy
  on the screen, and a changed copy, policy, or template returns to the first step. The written text is never
  stored. When the create request fails, the screen only reads the record again; it returns the written text if the
  record is still `prepared`, and it never sends again by itself. Closing the screen, closing the side panel, or opening another panel asks before it discards text
  (`askBeforeLeavingPanel` in `desktop/src/renderer/session/uiStore.ts`); changing the conversation keeps the screen.
  The screen that edits an existing GitHub or Jira issue (`desktop/src/renderer/work/IssueDraftPanel.tsx`) has the same
  two steps and asks in the same way. It divides the current text into section fields only when joining them gives
  the same text; otherwise the body is one field. "이 내용으로 게시" is off until the text differs from the issue. The
  result replaces the fields: published, unknown, changed elsewhere, or held because the masks cannot be restored
  (`desktop/src/renderer/work/IssueDraftOutcome.tsx`).
  Closing the window, quitting the app, or "새로 고침" in the menu asks in an OS dialog
  (`desktop/src/main/desktopExitGuard.ts`); on macOS and Windows that dialog can also keep the window in the tray
  (not for a reload). The same dialog protects unsaved edits of the task window, a task save with an unknown result,
  a commit message, a changed pull request form, images that were not sent, and a draft that could not be saved (for example over 20,000 characters),
  also when their panel is closed; it names each kind.
  A changed pull request form stays visible when a pull request appears elsewhere, but it cannot be sent then. The renderer reports only the
  kinds, never the text (`desktop/src/renderer/session/unsavedEdits.ts`). When the result is unknown, the
  creation screen does not send again: it re-reads the record or checks GitHub, and a rewrite needs an explicit duplicate acknowledgement
  (`desktop/src/renderer/work/IssueCreationPanel.tsx`, `desktop/src/renderer/work/IssueCreationOutcome.tsx`).
  The "변경" side panel lists the working-tree changes of the open thread's folder and can stage, unstage, discard,
  or open one file; the main process reads the file's state from git again before it acts, asks before a discard,
  and refuses conflicted files, files with a content filter (LFS), and discarding a folder
  (`desktop/src/main/gitStatus.ts`). "일부만 스테이지" in the "⋯" menu of an expanded tracked text file shows its unstaged hunks with individual stage
  and discard actions. Discard asks for confirmation and preserves staged content. Main reads the diff again
  and rejects stale hunk IDs; unsupported files retain the whole-file actions (`desktop/src/main/gitHunks.ts`).
  After each action the list, the open files, and the remaining hunks stay in place while the panel reads the new state.
  A changed PNG, JPEG, GIF, or WebP file of at most 20 MB shows its picture before and after the change side by side, with the sizes
  (`desktop/src/main/gitPictures.ts`); in the large view the arrow keys switch between the two.
  The commits of a turn, of the branch, and of the graph show them too, and a file without changed lines says why (binary, renamed, empty, mode only).
  The panel head has the branch, the file count, and the "보기" menu (comparison, split or unified, wrap, fold all,
  refresh); a comparison other than "모든 변경" stays visible in the head.
  Split or unified and the wrap choice apply to every diff, also in the conversation, and stay after a restart.
  The opened files, the lines in view, and the comparison stay when the panel closes, shows another tab, or shows another
  conversation. The files and the place belong to the folder; all of it is in the memory of the window (`desktop/src/renderer/conversation/reviewPlace.ts`).
  The search is always visible.
  It finds file paths and, from two characters, the added and removed lines of the comparison, also those of new files (`desktop/src/main/gitChangedText.ts`, at most 4 MB of changed text and 200 new files;
  the panel says when it searched only a part). The search does not run content filters that the repository configures. The found lines are listed above the files. A click or Enter opens the file and marks the line; Shift+Enter goes back.
  "봤음" marks a file as reviewed and folds it. "안 본 파일만" (off at first, kept in this app's local storage) removes
  reviewed files from the list; an open file stays until it is folded, and a file that changes after its review comes
  back. The mark belongs to the text that was read (`desktop/src/renderer/conversation/reviewedContent.ts`): a stage, a commit of other files, or a save
  of the same text keeps it. For a file whose text is not read (binary, more than 1 MB) each of these clears it. The review count always covers every file. The other file actions, the search inside a diff, and the line
  range are in the "⋯" menu of each file (`desktop/src/renderer/conversation/WorkingTreePanel.tsx`,
  `desktop/src/renderer/conversation/WorkingTreeFile.tsx`).
  Below the files is the commit form (`desktop/src/renderer/conversation/CommitForm.tsx`). Its button names the number of
  staged files, and one more button stages every change or takes that back; new folders with more than 200 files and
  nested repositories stay out. Main commits only when the branch, HEAD, and staged content are still the ones on the screen. It runs
  the hooks of the repository with the user's own Git settings and shows what a hook said when it refuses (`desktop/src/main/gitCommit.ts`). With a conflict
  the form is hidden, the next step is "충돌", and it opens a terminal.
  On the branch that receives the PRs of a GitHub repository, and on a commit without a branch, the step "브랜치" comes before "커밋". Its form moves
  the changes and the unpushed commits to a new branch, and puts the old branch back at its `origin` commit when that commit is an ancestor
  (`desktop/src/renderer/conversation/NewBranch.tsx`, `moveToNewBranch` in `desktop/src/main/gitPublish.ts`). A clean branch of this kind shows no delivery steps.
  When the PR of the branch is merged, "최신 dev 브랜치로 돌아가기" fetches `origin` and goes to the usual base branch, and "완료로 정리" does the same
  before it archives the thread, unless the user clears its checkbox (`returnToBase` in `desktop/src/main/gitPublish.ts`). The merged branch stays, and the notice names "브랜치 정리" for it. Akra offers this only in
  the main folder of the repository, and not when another folder uses the base, a tracked file has changes, or a turn runs in the folder.
  Commits that only this computer has on the base stay, and then the new commits are not received.
  "브랜치 정리" in the menu of the branch card of the commit graph panel lists the local branches that can go and deletes the chosen ones; it never changes the remote
  (`desktop/src/main/gitBranchCleanup.ts`). A branch is listed when a merged PR of this repository holds its last commit, or when `origin`'s base branch
  has the same change, whitespace included, for each of its commits. A branch in a worktree or in a rebase or bisect, a branch that receives PRs, one with an open PR, and `akra-agent/*` are never listed. A branch
  without a merged PR starts unchecked. Main deletes only a branch and commit that it listed. Git refuses a branch that came into use, and a branch that moved in the meantime is made again at its new commit.
  Below the form it lists the commits that the branch added after its base
  (the PR's base branch, else the remote branch that it was made from, else the usual base of the last ten PRs, else
  the branch of `origin/HEAD`), marks the ones that are not pushed, and shows the
  branch's GitHub PR with its CI state through `gh` (`desktop/src/main/gitBranch.ts`). It can push the branch
  to the remote branch of the same name (never a force push) and create a PR with `gh`; the main process asks
  before both and shows the target (`desktop/src/main/gitPublish.ts`).
  When `gh` is not installed, has no login, or cannot reach GitHub, the panel says which one it is. For a missing or ended login it offers
  "터미널에서 로그인", which opens the app terminal with `gh auth login`. The app never reads the token.
  Work in the app terminal does not take the focus away from the window. So when the output becomes quiet after Enter, the changes
  panel reads the folder and the PR again, and a list that waits for the login reads GitHub again (`desktop/src/renderer/terminal/terminalSettled.ts`).
  This stops ten minutes after the last Enter, so the end of a longer command shows when the user comes back to the window or refreshes.
  The panel counts the commits that only the remote branch has. "받기" fast-forwards the branch to the shown commit when the branch has no
  commits of its own. When both sides have new commits, "합치기를 초안에 넣기" writes the request in the draft. The reflog shows which of these commits
  this branch dropped by a rebase, an amend, or a reset. The panel names them and offers no button, because a merge brings them back. A push that is refused for this reason fetches `origin`, so that the panel can show the count.
  The panel also counts the new commits of the base branch, as `origin` was last fetched. It tries the merge (`git merge-tree`, Git 2.38 or
  later) and names the files that would conflict, before a PR exists. The result goes to a temporary folder, so the repository does not change. It does
  not try the merge when Git has a merge program configured. "충돌 고치기를 초안에 넣기" writes the request in the draft.
  When a push, a fetch, or a PR creation fails, the reason stays below the button until the next try or the next commit. It includes what a `pre-push`
  hook printed (the last 8,000 characters). "오류 고치기를 초안에 넣기" puts the reason of a failed commit, push, or PR creation in the draft of the open conversation and sends nothing.
  The form of a new PR starts with the subject of the oldest commit and the pull request template of the base branch (`.github/`, the top folder, or `docs/`).
  Without a template it starts with the body of the only commit, or with the list of the commits.
  The body field and the commit message field grow with their text, up to half of the window.
  While a push, a fetch, a PR creation, or the return to the base branch runs, its button says so. This state and the text of an unsent PR stay per folder when the panel closes or another thread opens, until the app closes.
  The panel reads the branch and its PR again when the window gets the focus (at most every 15 seconds) and every minute while the checks run.
  When a turn ends in a conversation that the user does not look at, Desktop reads the PR of its folder once, so a PR that the agent opened there is known too.
  This also holds for a turn that the Codex app or a Claude terminal ran (`watchEndsElsewhere`), but not for a PR that the agent pushed from another folder.
  When the user leaves that conversation or folder, Desktop keeps asking about the PR every minute until its checks end, for at most two hours and
  five folders. Then a notice and an OS notification say "PR #7의 CI가 모두 통과했습니다." or "PR #7의 CI가 실패했습니다."; a click opens the changes
  panel of that conversation. A pass is read again after 15 seconds, because a later job can start. While a turn runs in that folder, Desktop says
  nothing about the checks: the agent goes on, and the end of the turn has its own notice.
  Open files stay open and show their new content. When the PR cannot be read, the panel keeps the last PR and says so. During a
  turn the panel waits for the end of the turn. A PR that GitHub can merge and that has no check two minutes after its last update has no CI step.
  Review threads of the PR that nobody resolved are a step of their own ("의견 2") before the CI step, and the notice about the ended checks names
  their number. The step goes away when all are resolved. The count comes from a second GitHub question beside the one for the PR; when it fails, the panel shows the PR without the step.
  A PR in conflict with its base says "충돌" before the CI state, because GitHub starts no check for it. The panel offers the request to fix the
  conflict for the draft, and the GitHub panel hands such a PR to a new thread.
  A review request in that panel fills a new thread with a request to review the PR (`gh pr diff`); it is not sent, and it tells the agent to change nothing and to write nothing on GitHub.
  "실패 기록 넘기기" lists the failed and cancelled GitHub Actions jobs in the order in which they were made, because a last job that only collects the results
  ("CI Gate") holds no cause. A chosen job adds the end of its failed step to the draft, at most 6,000 characters. It leaves out the
  steps after the failure, and it puts a failed Node test that is far from the end first. In a narrow window the changes panel covers the
  conversation; adding text or diff feedback to the draft puts the two side by side and moves the focus to the composer.
  "PR 리뷰 댓글 넘기기" lists what is still to be answered: the open review threads with their replies, then what people
  wrote in reviews and in the PR conversation, newest first. It leaves out resolved threads and tells their number, and it
  leaves out bot status posts. One button adds a chosen text to the draft, and "코드에 남긴 의견 2개 모두 추가" adds all open threads at once.
  The list stays open until every text is added (`desktop/src/main/githubHandoff.ts`). Both hand-offs and the wide changes panel of a narrow
  window work in Codex conversations and in Claude conversations of this computer.
  For a normal `origin` tracking layout with the same fetch and push URL, the push dialog includes
  the last fetched destination SHA if known. Desktop checks that the reviewed source commit descends
  from that SHA and pushes the exact source OID with an explicit destination lease. A concurrent
  destination change cannot authorize a write, and a matching lease cannot authorize a rewrite.
  Without a reviewed tip Desktop uses a plain push, not a lease.
  [Graph base realignment](git-base-realignment.md) combines a reviewed local base reset and ordered picks in one journal record.
  The separate operator-only protected rewrite workflow is documented in
  [Protected Git destinations](git-protected-destinations.md). It uses an explicit fetch and an exact SHA lease.
  The "그래프" side panel (plan 27 G1, G2) shows the commit graph of the open thread's folder. It reads
  `akra/git/graph` when the panel opens, when the folder changes, and on "새로 고침"; it draws only the
  visible rows and reads the next page 60 rows before the end.
  Since plan 62 a card for the checked-out branch comes first (`desktop/src/renderer/git/BranchCard.tsx`): how many commits the branch has, how many
  of them are not pushed, and how many new commits its base has. The base and the numbers come from `gitBranchSummary`, as in the "변경" panel. The card says that
  it does not know the base instead of showing 0. "main 합치기" plans a merge of the last fetched base and "main 위로 옮기기" plans a rebase of every commit
  after the fork. The second button is off, with the reason next to it, when the branch has more than 32 commits, has a merge commit, or when the
  loaded rows do not reach the fork or a filter hides rows (`desktop/src/renderer/git/branchDistance.ts`). The card also tells when `origin` was last fetched, fetches it, and its menu holds
  the stash operations, "작업 기록" and "브랜치 정리". "이 브랜치" and "main 의 새 커밋" dim the other rows.
  A row shows the lane lines, the ref labels,
  the subject, the author, the relative time, and the short sha. A remote branch on the same commit as the
  local branch of the same name is one label; the label of the checked-out branch says "지금", "↑" marks a commit that is not pushed, and the checked-out commit has a hollow node
  (`desktop/src/renderer/git/`).
  Since plan 27 G2: while the panel is open and the window is visible, it reads `akra/git/refs` every 3
  seconds and, when the digest differs, reads the same number of rows again and keeps the top visible
  commit in place. When the first read fails, the same poll reads again. A click opens the commit from `akra/git/commit` (message, author, parents, and the changed files in the shared
  diff view): it covers the list in a narrow panel and stands beside it from 760 px. "목록" goes back to the same place. The up and down arrow keys and the find box move the marked row, and Enter opens it. The find box searches the loaded rows by subject, author, ref label, and sha prefix, dims
  the other rows, and "다음" reads up to 10 further pages of 1,000 rows when the loaded rows have no
  further match. The commit that a worktree has checked out carries a badge with the newest thread whose
  folder is in that worktree; the badge opens the thread. The open thread has no badge. A stash is one row, without the inner commits that Git makes for it. A backup ref has a dashed label, and a commit
  reached only from a backup ref is dim. Graph filters apply on the Gateway to full commit messages,
  authors, literal repository-relative paths, and selected branch ancestry. The local-branch preset
  includes commits reachable from local branches; the thread preset follows its worktree HEAD.
  Highlight keeps the unfiltered graph. Hide paginates only matches; changing criteria discards the cursor. An applied filter stays for the folder, so one line under the tools names it and clears it, also when its branch is gone.
  Desktop remembers the last applied view for each thread working folder, including the hide toggle.
  Unapplied edits, selections and cursors are not saved. Reset clears only that folder’s preference.
  The open commit and the choice between all commits, "이 브랜치" and the new commits of the base stay in the memory of the window for each folder,
  so the panel shows the same place after it closed or showed another tab. Picked commits do not stay.
  Switching to hide keeps a selected commit if it is present in the loaded results.
  Right-click a row to open the commit with its "다른 작업" menu. With a commit open,
  Cmd/Ctrl+G or the palette command “선택한 커밋 작업” opens the same menu. Picking an action only
  requests its preview. Execute is a separate confirmation in the plan.
  "여러 개 고르기" shows the row checkboxes and picks up to 32 commits for one cherry-pick. The plan orders ancestors first, excludes
  patch-equivalent commits, lists predicted conflict paths, and marks later predictions as dependent
  on resolution. Merge commits are rejected. Git executes one pick at a time under the repository
  queue. The operation journal records its worktree, original ref and last verified tip. After a
  conflict, continue, skip or abort it from the card or the operation log. A completed sequence can be undone
  only while the recorded branch and tip still match.
  Since #2851 the panel can be maximised (the button next to "패널 닫기"). The maximised panel adds a ref
  list on the left (local, remote, tag, backup, and worktree groups; a click selects that commit); the
  commit stands beside the graph. In the card a status strip writes an unfinished git operation, the number of conflicted files, and a
  HEAD without a branch; it shows only when one of them is true and follows the 3-second `akra/git/refs`
  poll. It holds the buttons that open the conflicted files and continue, skip or abort the operation, and it replaces the merge and move buttons. When the "변경" panel has read changed files for the same folder, the top row is "커밋하지 않은
  변경 · 파일 N개" and opens that panel; that count is refreshed when the "변경" panel reads, not by the
  poll. While a plan is open, the graph draws the branch (or `HEAD`) it moves as a dashed label and a
  dashed ring at the commit it moves to. Stashes have their own group.
  An open commit has one line of operation buttons at the bottom, each only when it applies: cherry-pick this commit or the picked ones, merge up to here,
  apply this stash, check out a local branch that is on this commit, and "다른 작업". That menu holds copy sha, a checkout without a branch, the move
  onto this commit (`realign`), "순서와 원격을 정해 옮기기…" (a dialog with the order and the remote check), moving another local branch here, and reset, which is last.
  A move never has an empty list of commits: the menu offers it only when the commits to remake are known.
  A button reads a plan from `akra/git/plan` and shows it next to the button
  as text (the move, the commits that leave the branch, the pushed commits whose sha changes, and the blockers); nothing changes until
  "실행". When the Gateway answers `stale`, the panel shows the new plan and does not run it. When the checked-out branch changed, or a move no longer has every commit of the branch, the panel closes the plan and asks for a new choice (`movedAway` in `desktop/src/renderer/git/gitOperations.ts`). A
  finished operation shows one notice line with "되돌리기", and "작업 기록" in the menu of the card lists the journal. "실행"
  and "되돌리기" are off while the open thread, or another thread whose folder is in the same
  worktree, has a turn in progress (`desktop/src/renderer/git/GitOperationViews.tsx`). The daemon also
  refuses (#2850): the Gateway remembers, per client connection, each thread's folder and whether its
  turn runs (from the app-server messages it relays), and a plan gets the `turn_running` blocker while
  a thread whose folder is in the target worktree has a turn in progress. So requests from the CLI or
  any other client are refused too. Turns that do not pass through a Gateway connection (the kernel's
  own app-server connection) and threads whose folder the Gateway has not seen are not counted; when
  a connection closes, the Gateway forgets what it saw on it. Operations wait in one queue per
  repository (all worktrees of a repository share it), so a long operation in one repository does
  not hold another. "되돌리기" of a reset or a checkout shows only in the worktree that ran it.
- Planning: `crates/services/src/application/service/planning/`, `crates/domain/src/domain/planning/`
- Parallel: `crates/services/src/application/service/parallel_mode/`, `crates/domain/src/domain/parallel_mode/`
- App-server adapter: `crates/outbound/src/adapter/outbound/app_server/`
- SQLite authority: `crates/outbound/src/adapter/outbound/db/sqlite_planning_authority_adapter.rs`

### Desktop provisional thread titles (#2913, initial slice)

Unnamed threads use a bounded preview title in the list and conversation. A fresh local thread receives an in-memory provisional title after its first accepted meaningful text input. Explicit provider names take precedence; manual rename, archive, and reconnect invalidate pending candidates. The local Gateway offers a default-off auxiliary generation route. Explicit `AKRA_CONVERSATION_AUXILIARY_BACKEND=codex` selects an experimental bounded ephemeral Codex app-server route with existing ChatGPT Codex login (only verified 0.171.0 contract). Title and next-input generation require separate exact opt-ins AKRA_CONVERSATION_CODEX_TITLE=1 / AKRA_CONVERSATION_CODEX_NEXT_PROMPT=1. A separate process checks effective isolation (including legacy notify) and account type before the turn. A bounded blocking owner retains the child slot through cleanup. The existing Responses API route uses dedicated OS keyring credentials and per-kind model settings. Routes are mutually exclusive with no billing fallback. The Codex route does not inherit the original thread or use native prediction/sample. The isolated process leaves `openai_base_url` unset so a ChatGPT login reaches the ChatGPT backend. Real subscription inference for both kinds was observed on macOS (2026-12-09); model quality acceptance is not yet met. A direct eligible input can receive a title candidate; an observed successful live turn with matching user/final text can receive a transient next-input suggestion. New local root conversations with next-input generation enabled can include up to eight previously observed, successful plain user messages (bounded 4 KiB JSON); no old assistant/tool history is read, and known context gaps suppress suggestions rather than silently removing constraints. Resumed conversations retain the latest-turn-only contract. Tab or an explicit button inserts the suggestion into the draft without sending; revision/TTL/context checks discard stale candidates. No automatic official name write is made because the stable name API has no CAS; the user may review and save. The Codex runtime manifest still declares native `auxiliary_title` and `auxiliary_next_prompt` as `unsupported`; the independent Gateway capability is distinct. Unconfigured settings remain unsupported. The settings usage read shows process-local per-kind observations, including reported token counts (missing is unknown; partially observed cumulative totals are labelled as lower bounds) and latency, not actual billed cost. See [auxiliary design](../design/conversation-auxiliary-2913.md), [next prompt design](../design/next-prompt-2914.md), and [acceptance limits](../validation/ai-ux-acceptance-2913-2914.md).

### Jira feedback rejection (#2863)

Authorized Jira feedback writes distinguish direct HTTP 400, 401, 403 and 404 responses from unknown outcomes (timeouts, lost connections, 5xx, local credential errors). A definitive rejection is recorded as a terminal non-effect in the existing abandoned journal state with typed `jira_rejection` evidence, and counts as a sent publication attempt. Neither the same immutable intent nor an equivalent automatically regenerated intent can send again under the same owner, credential/policy binding, and operation basis; no reconciliation or human-confirmation wait is created. Unsent abandoned records lack that evidence. When a read or a check before the send fails, for Jira, Linear or GitHub, nothing was sent: the record is abandoned as unsent and the next cycle tries again. Existing records remain readable; older binaries do not understand the new optional field on rejected records. No error body or credential is stored.


### Context scope selection and agent CLI (#2823, #2824)

The local Gateway validates task IDs and relative worktree paths. It rejects symlinks, reparse points, paths outside the repository, and ambiguous paths. `akra/context/select` reports selection reasons for task links, path prefixes, repository links, pins, and exclusions. A focused task or path includes repository-only documents when pinned. `akra context list|show|changes` reads this metadata. The caller can use an approved provider to read the URI returned by `show`.

`akra context search --query <phrase> --json` searches local document metadata with SQLite FTS5. It accepts the same task and path filters as `list`. It returns selected matches and pins, with their sources and last observed versions. `rename` corrects a local title and `unlink` removes an exact scope association. Both require CLI confirmation. Scope refresh and preference changes use the local Gateway. Remote profiles receive no local search results. [Work context contract](../plan/22-akra-work-context.md#a03-메타데이터-검색-3487)

The local Gateway associates documents with file paths after confirmed successful turns. It uses completed file changes with a single referenced document, verified commit references, and same-repository PR diffs with locally available Git objects. `akra context observation --thread-id <id> --turn-id <id> --json` shows accepted evidence and why associations were skipped. Manual links and repository pins and exclusions still apply. [Automatic path associations](../plan/22-akra-work-context.md#a03-자동-경로-연결-3486)

### 저장소별 Dot 전문 작업 위임

기본 설정은 그대로 유지한다. 운영자가 대상 저장소와 Dot에 대한 공유를 명시적으로 허용한 경우에만
Gateway의 비공개 Akra 홈 아래 `akra-work/specialist-dot.json`에 다음 값을 저장하고 Gateway를 다시 시작한다.
값은 해당 작업 장부의 GitHub 저장소 ID, 작업 폴더, 설정에서 선택한 Dot ID와 정확히 일치해야 한다.

```json
{"repositoryId":"REPOSITORY_ID","workspace":"WORKSPACE","dotId":"DOT_ID"}
```

- 엔진 설정에서 Dot과 Codex를 켠다. Dot을 끄면 이후 전문 작업은 기존 경로를 사용한다.
  파일을 제거하고 Gateway를 재시작하면 저장소별 허용을 해제한다.
- 기획, 조사에 쓰는 파일 탐색, 분할, 결과 읽기, 검토는 같은 Dot 방에 요청한다.
  허용된 자료와 코드 일부가 이 방에 남는다. 기존 구현 위임과 별도로 적용한다.
  대화 해석과 작업 중 질문 판별은 오케스트레이터가 맡는다.
- 작업 시도와 예산을 먼저 저장한다. 본문은 메시지당 7,500자씩 최대 다섯 개까지 보낸다.
  허용 범위를 벗어나거나 분량, 남은 전송 횟수, 최소 전송 간격 때문에 보낼 수 없는 요청은 전송 전에 기존 Codex 경로를 선택한다.
  보낸 뒤에는 같은 시도를 재전송하지 않는다. 방의 발신자와 요청 표식이 맞고 결과 형식 검증을 통과한 답만 사용한다.
- Dot이 PR을 통과시켜도 같은 변경을 격리된 Codex 세션이 독립적으로 검토한다.
  검토가 일치한 뒤에도 기존 병합 조건을 적용한다.
