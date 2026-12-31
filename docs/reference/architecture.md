# Runtime Architecture

[한국어](../ko/reference/architecture.md)

This is the canonical architecture and authority reference for the shipped runtime. The Desktop and
CLI use the Gateway and storage boundaries below. References to the retired fullscreen adapter in
the detailed contracts describe the pre-R6 implementation, not an available client.

The arrows below are **compile-time source dependencies** (`A -> B` means A imports contracts
owned by B). They are not the order in which a command executes:

```text
adapter/inbound/{cli,gateway,admin_api,telegram_bot} -> kernel_protocol, application inbound ports and domain/core contracts
kernel_protocol -> core + application ports + domain
application services -> inbound ports + outbound ports + domain
adapter/outbound -> application ports + domain
kernel -> core + application + kernel_protocol + domain
adapter/inbound/gateway -> kernel (only the names that `src/kernel/mod.rs` reexports)
composition -> kernel + kernel_protocol + core + application + adapter/outbound
```

The normal client **runtime flow** is:

```text
Desktop / CLI request -> Gateway or local command port
  -> repository kernel -> core reducer / application control plane
  -> scoped effect + outbound adapter -> bounded completion mailbox
  -> owning reducer -> snapshot, recorded event or typed result
```

Only composition instantiates concrete services. Stored CLI operations may use the existing local
command port with the same repository lock; queries and help do not start the Gateway. UI focus and
rendering are client concerns. See [preserved runtime boundaries](../validation/tui-r7-retired-paths.md).

See the [A0 execution ownership baseline (Korean)](../validation/execution-ownership-a0.md) for the
pre-refactor call sites, writers, test obligations and criteria for extracting a crate.

## Layer Ownership

| Layer | Owns | Must not own |
| --- | --- | --- |
| `adapter/inbound` | input mapping, rendering, local focus/editor/selection state | domain policy, durable task truth, dispatch policy |
| `core` | framework-free client runtime: command/event/effect/completion flow, process-local client state, projections, snapshots | business/domain authority, TUI/HTTP/Telegram types, application services, or concrete DB/Git/filesystem adapters |
| `kernel_protocol` | `akra/kernel/*` wire types and their conversion to and from core types; inbound adapters and composition both use it | transport, application services, composition, or adapters |
| `kernel` | the running repository kernel: host thread, runtime, effect execution, event journal, observers, and the features attached to the host cycle | object construction, adapters, transport, or composition |
| `application/service` (package `akra-services`) | implementations of inbound use cases, orchestration, ordering gates, transactions, control-plane handles | widgets, terminal events, transport DTOs |
| `application/port/inbound` (package `akra-ports`) | adapter-facing use-case interfaces plus request/response contracts | service implementations, transport-specific mapping |
| `application/port/outbound` (package `akra-ports`) | integration capabilities required by application services | service implementations, concrete integration details |
| `platform` (package `akra-platform`) | configuration, diagnostics, private files, local IPC, subprocesses, and the user resource locations | domain policy, ports, adapters, or composition |
| `domain` (package `akra-domain`) | pure invariants, validation, decisions, state transitions | async runtime, IO, logging, UI, database, filesystem, or Git calls |
| `adapter/outbound` (package `akra-outbound`) | app-server, DB, filesystem, Git, GitHub, and Telegram integration | business policy |
| `composition` | dependency construction and concrete wiring | domain decisions |

Mapping stays in adapters and `kernel_protocol`. Only the two files that assemble the Gateway process
(`production.rs` and `production/gateway_startup.rs`) reach an inbound adapter from composition; the
architecture suite rejects a third one. Policy stays in domain or application services. Inbound adapters retain
only inbound port capabilities; composition injects service/use-case implementations behind those
traits. Cross-adapter stream contracts live at the application boundary instead of inside a service
implementation; concrete integration capabilities remain outbound ports. The CLI and Telegram
paths use narrow `PlanningControlPort`, `PlanningWorkspaceMaintenancePort`,
`PlanningTaskToolPort`, `ParallelModeControlPort`, and `ReviewCenterQueryPort` contracts rather
than full service graphs. Admin uses `PlanningAdminPort`, `ParallelModeAdminPort`,
`AdminDebugPort`, `ParallelAgentProfilePort`, and `AppServerPromptLogQueryPort`; its Axum state has
no concrete application service or outbound repository capability. Review-center, parallel-agent
profile, and app-server prompt-log values are domain-owned contracts; repository ports persist
them but do not own them. The headless runtime uses typed core input; the planning read model lives in the
application service (`services/planning/application_projection.rs`), and Admin reads it through `PlanningAdminPort`.

An inbound port is required where a driving adapter enters an application use case. Internal
single-purpose helpers do not gain mirror-image interfaces merely because they are named services;
the application facade may implement several narrow adapter-facing inbound ports. Conversely, host
effects are never hidden in those services. `ParallelModeRuntimePort` is the outbound boundary for
pool locking, environment and process identity, guarded Git execution, path identity, secure
normalization staging and atomic moves, and pool-local runtime mirrors. Application services retain
the ordering and recovery policy while the Git outbound adapter owns commands, syscalls, and
filesystem object checks.

The architecture suite enforces this split across production application sources. Direct
filesystem, process, environment, trusted-executable, and Git-helper references—including direct
`Path::exists()` and `Path::symlink_metadata()` calls—fail the boundary guard. The guarded roots
must cover at least 90% of Rust sources, so adding an unguarded layer also fails the suite. The
domain layer is the package `akra-domain` (`crates/domain/`), the host support is the package
`akra-platform` (`crates/platform/`), the ports are the package `akra-ports` (`crates/ports/`), the
services are the package `akra-services` (`crates/services/`), and the outbound adapters are the package
`akra-outbound` (`crates/outbound/`), so the compiler rejects their references to an outer layer.
Services and outbound adapters do not know each other. The root names them only through its `crate::`
paths. In the root, `src/application/service/` and `src/adapter/outbound/` hold only the tests that need
both layers or composition.

The process-lifetime parallel control-plane handle and completion channel belong to the
`ParallelModeAdminPort` implementation. Browser requests map transport actions to typed admin
commands, while the application service owns enable/dispatch/refresh/disable policy and drains
effect completions through the same handle.

Configuration is a composition-time, secret-free snapshot rather than a second TUI or domain
authority. `configuration::ConfigurationService` validates and merges built-ins, global TOML,
legacy repository Git compatibility values, worktree TOML, environment variables, and process-only
command overrides by leaf. Composition installs that resolved snapshot before constructing the
runtime and injects it into TUI, GitHub, parallel, diagnostics, Admin, app-server, and subprocess
adapters. File reads and mutations stay in the configuration boundary; adapters do not independently
read an environment variable or repository config to redefine a resolved setting. An explicitly
targeted workspace rebinds only its project-TOML and legacy-Git layers while preserving the original
global, environment, and command-line snapshot. Thread-specific
conversation options are a durable outbound capability: the app-server adapter records submitted
options and restores them without rewriting another thread's state.

## Core Runtime

`src/core` is the framework-free **Client Runtime** outside the business hexagon, at its inbound
client boundary. It is a long-lived state coordinator for the native client, not another business
layer and not a replacement for application or domain. CLI, Admin, and Telegram may enter the same
application use cases through inbound ports without hosting the repository runtime themselves. Its
explicit contracts are:

- `AppCommand` or `CoreInput`: user, lifecycle, tick, or completion intent
- `Effect`: work core requests outside itself
- `Completion`: an effect result returning through the same input queue
- `AppEvent`: externally useful transition
- `AppSnapshot` and projections: adapter-facing read models

Composition owns the headless `NativeClientRuntime`. It alone assembles the bounded mailboxes,
`CoreEffectRunner`, `CoreRuntime` driver and application-owned parallel control-plane handle.
The repository host sends typed `NativeClientEvent` values and reads owned snapshots. Core and
parallel workers send completions back to the owning reducer through private mailboxes; outside
clients cannot operate the raw driver or handle.

`NativeClientRuntime::run_host_cycle(now, wait, max_inputs)` is the runtime host. One cycle waits up
to `wait` for a Core input on the blocking mailbox, drains pending inputs, then feeds
`CoreInput::Tick` and the parallel tick. The kernel host waits until the next clock deadline
(`NativeClientRuntime::next_deadline`: the GitHub review poll and the parallel control-plane tick
work), reads the clock after the wait, and sleeps until an input when no deadline exists (a 30 s
safety net bounds that sleep). The host, not an
inbound adapter, owns the clock, the post-turn evaluation start (`EvaluateCompletedTurn`), route
resolution, and the auto-follow submission (`SubmitAutoFollowTurn`). Architecture tests keep these
host-only inputs out of `src/adapter/inbound`, and a headless test runs turn end, evaluation, and the
follow-up turn with host cycles only.

Core keeps conversation turn state per thread. Opening a conversation or a new draft changes only
the shown thread: a session with a running turn, auto-follow, post-turn evaluation, stop, or steer
moves to a background list, and the shown slot gets a fresh session that keeps the auto-follow
settings and turn options. Inputs find their owning session by correlation. A background session
finishes its turn, evaluation, and follow-up turn; reopening its thread brings it back. Only one
conversation turn runs at a time across all threads. (Core also has rules for a turn concurrency of
two or more, which only tests and the kernel simulation use: one thread holds the auto-follow lane,
the turns of other threads settle without continuation, and a queued thread prompt goes out when its
thread has room; plan 18 Q5-3.) Auto-follow policy changes reach every session,
and a stop request stops every provider session. The client receives no stream projection,
evaluation start or settlement, auto-follow result, steer result, approval decision result, or
worker-panel history from a thread it does not show; the shared planning-runtime projection still
updates. Approval review persistence stays one shared serial queue, but each session keeps the turn
whose persistence failure it reports, so a turn on another thread does not take that slot; a failure
for a thread that is not shown gets no stream projection. A load deferred by a session
rename also keeps the left session; only a session waiting for stop settlement stays in the shown
slot and is cancelled as before. The TUI lets the user open another session or a new draft while a
turn runs. Core publishes `ThreadActivityChanged` with a summary of every busy thread, the shown one
included: running, the active turn id, the pending approval request, and auto-follow. The session list
marks those threads. An approval decision finds its thread by approval id and a steer by thread id,
so a client can act on a thread it does not show; an undecided approval still expires as before.
`SubmitThreadPrompt` sends a prompt to a thread by id: Core prepares it (as `PrepareManualPrompt`
does) and then submits the turn into that thread's session, in the background when the thread is
not shown. Core refuses an unknown thread and a busy one before the preparation, because the
preparation writes a planning task. It also refuses while parallel mode is on, or before the host
has reported the parallel mode: Core reads the parallel control plane value before each input. When the
preparation ends, Core checks the mode again; if parallel mode started meanwhile, or another turn
took the slot, Core starts no turn and reports the queued planning task id so a client does not
resend the prompt. When another turn (or a pending stop) refused the submission, Core keeps the
prepared prompt in memory. The host's post-turn reconcile offers `ResubmitQueuedThreadPrompt` once
every session is idle and no preparation runs, so auto-follow continues first. Core then submits the
prompt once and reports `submitted`, or `dropped` with `rejected_again` if that also fails (it does
not keep the prompt again). It submits nothing when parallel mode started (the slots take the task,
reported as `queued` with `parallel_mode_started`) or when the planning projection shows the task
done or cancelled (reported as `dropped` with `task_finished`). The queued prompt counts as remaining
work. Core also keeps kernel records
(`KernelEvent`) in a buffer apart from the client events: the queue and its settlement, every
accepted turn submission (taken from the `SubmitTurn` effect, auto-follow included), turn start and
end (the difference between two thread activity summaries, so background threads count), the
post-turn route, and the reason a thread prompt was refused before preparation. `NativeClientRuntime`
drains the buffer after every dispatch. A repository kernel built by `build_kernel_for_workspace`
writes those records to the `kernel_events` table of the planning SQLite store of its workspace
through a recorder thread. After
it takes the repository lock, it reads that log and restores the open queued prompts with the
host-only `RestoreQueuedThreadPrompts`, so a restarted kernel submits them once when idle. The
restore reads only the queue kinds. Each append keeps only the latest 10,000 records of the other
kinds; the queue kinds stay for the restore. The `history` kernel query pages through the log by
cursor on the kernel host thread. The recorder keeps at most 8 MiB of unwritten batches (one larger
batch is accepted when nothing is pending); at the limit it drops the new batch instead of blocking
the kernel. Its state (`KernelRecorderHealth`: `degraded`, `saturated`, `pending_bytes`,
`failed_events`, `dropped_events`) rides on every `history` answer as `recorder`; `degraded` stays
set for the life of that kernel once a batch fails or is dropped. The repository kernel is the only writer of its log, so it
numbers the records itself, starting after the stored maximum, and sends each one live as a
`recorded` kernel event with the same sequence; a client that gets `resync` reads `history` after
the last sequence it saw. A `turn_ended` record carries the terminal outcome when the dispatch input
reported it. Approvals are records too: `approval_requested` (thread, turn, approval id, request kind,
a summary of at most 200 characters; never the command, patch, or paths) and `approval_resolved` with
`accepted`, `declined`, `timed_out`, `withdrawn` (gone without a decision), or `lost`. When a kernel
attaches its log, it closes every approval the previous kernel left open as `lost`, because that
request belonged to the previous kernel's app-server connection. `akra/kernel/describe` answers with the
kernel spec. Names and meaning are written once in `spec_names!` tables: command kinds with their
scope, effect, idempotency, and rejections, record kinds, and the one reason list `ReasonCode` in
`domain::kernel_spec`; methods, queries, events, and error codes in the inbound adapter
`kernel_protocol`. Core turns a thread prompt admission into a reason once
(`ThreadPromptAdmission::rejection`); the receipt, the record, and the event use that value. The
next steps of each reason and error (`next`) are an exhaustive match in `kernel_protocol::next`,
because the steps name queries and events of the adapter. Shapes are JSON Schema derived from the serde wire types with
`schemars`; code comments are removed from the schemas. The exported value is
`schema/akra-kernel-spec.json`, and a test fails when the file differs from the code
(`scripts/refresh_akra_kernel_spec.sh` rewrites it). Client commands are records as well: before the runtime runs a command
that came with a descriptor, it numbers a `command_received` record (command name, thread, a
fingerprint of the content, the optional idempotency key) and hands it to the recorder; the
sequence of that record is the operation id. The descriptor also carries `confirmed` and `caller`.
The runtime refuses a command whose spec effect is `destructive` when `confirmed` is false, before
it records anything; the protocol adapter only reports the `confirm` field
(`KernelCommand::confirmed`). The gateway puts the `client_name` of the attach into `caller`, and
the runtime writes it to `command_received` (at most 64 characters). The recorder writes on its own
thread, so the command runs before the record is on disk. A command that core refuses at once adds `command_rejected`.
The set of handled idempotency keys is a projection of the log: it lives in memory while the kernel
runs, forgets what the log has trimmed, and is rebuilt from the command kinds when the log is
attached. A resend with the same key and fingerprint does not run again while the kernel runs and
after a restart that wrote its records; after a crash that lost the record it runs again (the crash
recovery contract is in [kernel-crash-recovery](kernel-crash-recovery.md)). A kernel
without a log refuses a command that carries a key.
The state of an operation is not stored. `operation_states` folds the records that carry an `op_id`
(`command_received`, `command_rejected`, `command_completed`, the queue kinds, and the turn kinds);
the last record of an operation gives its state. `command_received` records the completion rule the
receiving kernel used (`completion`), and the state uses that recorded rule, not the rule of the
running binary. A command record without it (written before K4-4) is treated as a command that
reports no end, and a restart does not close it. The runtime puts the operation id into
`SubmitThreadPrompt` after it records the command (`AppCommand::with_operation`). Core carries it
through the prompt preparation, the queued prompt, and the thread session of the turn
(`ThreadSession.operation`), so `turn_submitted`, `turn_started`, and `turn_ended` name the
operation. A command that ends without a turn gets `command_completed`: a failed preparation, a
hand-over to parallel slots at the first attempt, or a turn submission that closes before a turn
started. The five commands that run one effect (rename, planning reset, stop, steer, approval
decision) reach Core as `AppCommand::OfOperation { op_id, command }`. Core handles the inner command
as before, then binds the operation to the correlation of the effect that the command made
(`CommandEffectKey`, kept in `ConversationTurnFeatureReducer` next to the kernel records). When the
completion of that effect comes back, Core records `command_completed` with `done` or `failed`,
also when the feature reducer ignores a stale completion. The correlation types do not carry the
operation id, so the feature reducers did not change. A command that made no effect and was not
rejected ends as `failed` in the same dispatch. When a kernel attaches its log, `restart_closures` closes every turn that started without
an end as `turn_ended` with `lost`, and every other open operation as `command_completed` with
`lost`, except the operation of a queued prompt, which the new kernel submits again. The
`operation` kernel query reads the log after the operation id on the kernel host thread and adds
the latest records the runtime keeps in memory, because the recorder may not have written them yet.
The table
is created on first use, without a schema version change, so older binaries still open the store.
`RepositoryObserver` (`src/kernel/repository_observer.rs`) reads the workspace git state through
`RepositoryStatePort` on its own thread, so the kernel thread never waits for git. Each host cycle
takes the latest state; `RepositoryState::change_from` in the domain decides whether it is a
`repository_changed` record. The last state comes from the log when the log attaches.

`KernelJournal` (`src/kernel/native_client_runtime/journal.rs`) owns the record numbers, the recorder,
the latest records, and the records the host still has to publish. Every kernel record goes through it, so one
place gives the sequence. `KernelFeature` (`feature.rs` beside it) is the shape of a feature that only records
events in the host cycle: the runtime calls each attached feature with the journal and does not know which
feature it is. Repository observation, task evidence, and task verification are such features. A feature that
answers commands or client queries (issue collection, PR creation offers) does not fit and stays in the runtime.

The TUI runtime drops kernel records. Reopening a thread
shows its live runtime state; its transcript is reloaded from the provider.

`CoreRuntime`, its effect executor, and its input mailbox are crate-private implementation details,
not a library SDK. Only composition may assemble them. The production callable surface of
`NativeClientRuntime` is closed to event dispatch, the host cycle, and owned read-only
snapshots/projections. It exposes no raw runtime, runner, sender, service, mutable state reference,
or borrowed projection. Rust-aware architecture tests pin both visibility boundaries and the exact
facade method ledger, and mutation fixtures prove that reopening a raw type or adding a mutable
facade capability fails `cargo test`.

Every `CoreEffect` variant is structurally paired with one exhaustive dispatch arm. Except for the
two typed local invalidations, an arm must enter exactly one audited completion worker, emit an
immediate `EffectCompleted` input, or use the separately audited turn-terminal worker. Architecture
tests parse the enum, dispatch match, launcher, and runtime trait delegation as Rust syntax, so a
new completion-less arm, wildcard, conditional launcher, or direct TUI worker fails `cargo test`.

The application-owned parallel control plane follows the same totality rule for its seven effects.
Every effect is exhaustively dispatched either through the shared panic-total completion sink or
through its audited synchronous settlement path; wildcard arms, guarded arms, detached workers,
and completion-sink bypasses fail the architecture suite.

Only `CoreRuntime` drives mutable client-runtime state. Adapters must not construct or mutate
`CoreController`, `AppState`, or `TurnStreamState` directly. Effect executors may perform work and
return a completion, but they do not own or mutate runtime state.

`CoreController` is the exhaustive root router, not a bag of per-feature leases. Its private state
is fixed to four typed slices: `AppState`, session, conversation/turn, and planning. Each feature
reducer owns its generation counters, active correlations, cancellation flags, and
exact-completion checks behind methods; the root only
coordinates cross-feature ordering and projects accepted results into `AppState`. Rust-aware
architecture tests reject additional raw controller fields, visible reducer authority fields,
forbidden reducer dependencies, and silent wildcard handling of conversation stream authority.
`AppState` is physically nested in the controller's private child module. Only the root controller
can name its projection writers; feature reducers return typed local reductions and cannot import
the snapshot store. An AST guard rejects a sibling state module, wider state or writer visibility,
and any visible snapshot storage field.

This establishes one serialized reducer ingress for ClientEvent flow. Retaining the internal
`AppCommand` / `CoreInput` names and not physically enqueueing synchronous UI-originated events do
not create another semantic writer. Global parallel-cleanup state remains owned exclusively by the
application control-plane; the TUI reads its typed owned presentation projection without retaining
or reinjecting a second notice ledger.

The adapter's bounded `BackgroundMessage` lane is presentation-only in production and carries only
operator alerts. Session, conversation, turn, planning, and parallel semantic results
cannot be added to that lane without failing the Rust-aware architecture guard. The same guard
compares every `NativeClientEvent` variant with one unguarded exhaustive dispatch arm, so adding a
new event cannot silently create an unrouted or wildcard-routed state path.

Session loading, conversation selection, turn submission, stream reduction, completion,
and post-turn evaluation use this flow. Parallel mutation remains application-owned but enters the
same client-runtime facade; only composition retains `ParallelModeControlPlaneHandle`. Core may copy
the projection but must not own a second parallel runtime.

`AppState` keeps that full read model as one `Arc<AppSnapshot>` copy-on-write authority.
`CoreDispatchOutcome` and the generic `SnapshotChanged` event share the exact snapshot allocation
for their transition; unchanged, stale, admission-only, and turn-stream inputs therefore clone only
the `Arc`, not the loaded conversation or session catalog. An accepted state mutation uses
`Arc::make_mut`, so a caller retaining an older outcome continues to observe its exact prior
revision. The explicit `snapshot()` pull remains an owned read for consumers that require one.
Snapshot pointer identity and `AppState` revision are not dispatch identities: controller-only and
turn-stream transitions can emit ordered events while sharing the same `AppSnapshot`, so adapters
must still apply every outcome event in order.

Post-turn evaluation also enters Core before changing the planning-worker panel. The command
is admitted only for the latest confirmed completed terminal with no active turn, no already
applied evaluation, and no exact evaluation already in flight. Stale, wrong, and duplicate starts
emit neither an event nor an effect. Core assigns a monotonic correlation over generation, thread,
completed turn, turn workspace, and planning workspace; the effect and completion carry that same
correlation. Only the active correlation of the owning thread session may settle, so delayed or
duplicate A→B→A completions cannot clear a newer lease. Leaving the conversation keeps the lease in
the background session instead of pruning it; a new turn in the same session still prunes the old
lease. Core also checks the execution's outer identity,
nested provenance, optional queue-mutation receipt, and output workspace. Composition converts
malformed worker output into one correlated, redacted failure execution without mutating the shared
continuation gate before Core admission. The continuation gate keeps shared lifecycle generation
separate from request-local worker validity, so a stale timeout cannot cancel a newer request that
captured the same lifecycle generation. Core retains the last exactly accepted
`PlanningWorkerPanelState` as the history seed and resets it when the conversation lifecycle is
invalidated or replaced. The adapter's request field is a neutral compatibility placeholder, not
history authority. After admission, Core clones its own seed, preserves it for an explicit
settlement pause, otherwise selects `RepairRunning` for a protected planning-file change, preserves
it for an empty queue with stop policy, and selects `RefreshRunning` for every remaining case. Core
overwrites the effect request with that accepted state and emits the same state as
`PostTurnEvaluationStarted` before dispatching the asynchronous effect. Only a completion that
passes the active correlation, nested execution identity, and turn-authority checks replaces the
next history seed; stale, duplicate, identity-mismatched, or lifecycle-pruned completions cannot
change it.
The TUI only assigns started and completed projections and no longer seeds evaluation from its
display copy, retains a raw application/planning handle, or calls a planning workspace/runtime use
case directly.

The kernel, CLI planning, Admin, and Telegram compositions run prompt-log privacy maintenance
synchronously while they are built. Capture enabled selects retention purge, while capture disabled
selects full clear. A failure writes a warning without the error text and does not stop the start.

Sensitive Core worker scopes share one permanent delegating panic hook: marked worker panics emit
only a fixed redacted observation, while ordinary panics continue through the prior hook.

Turn submission admission is core-owned and single-flight. The TUI stages prompt intent without
clearing the editor or appending transcript history, then commits that local projection only after
core emits an accepted admission. An active submission produces an explicit rejection event and no
worker effect, so adapter and core state cannot diverge into a phantom "starting turn".

Runtime stop admission is also core-owned. `:stop` still pauses auto-follow and parallel automation
in the TUI immediately, then sends a correlation-free command. Core assigns a monotonic stop
generation, roots it in the active turn submission when one exists, admits one request at a time,
and drops stale or duplicate completions. Composition serially broadcasts the existing
`request_stop_all_sessions` signal. A successful request made before `TurnStarted` is synchronized
exactly once after the first correlated start; a provider-call error reopens admission, while a
fail-closed interrupt stream notice does not reopen it before an exact retry, terminal, or
conversation transition. The outbound signal remains intentionally global, so Core correlation
governs admission and lifecycle but does not narrow which runtime sessions receive `:stop`.
A stop also records each running background turn as a target. That record names one turn, has no
attempt of its own, and does not block new turns; a turn that has not started yet is interrupted
alone once it starts. When its thread is shown again, a new `:stop` replaces the record.
A turn on the shared Gateway app-server continues after its connection closes. The adapter therefore keeps
a stop pending until `turn/start` returns the turn id. When the stream of such a turn fails or
ends without a terminal event, the adapter interrupts the turn over a new connection. The interrupt
response is not proof of the end: the adapter waits a bounded time for `thread/read` to show that the turn
ended. Without this proof it reports that the turn may still be running, and it stops that turn again before
the next turn of the same thread.
Provider execution runs outside command dispatch. If a turn or conversation transition invalidates
an in-flight attempt, Core invalidates the worker permit and keeps the stop lease until its exact
completion; new turn admission and a newly requested conversation load wait for that settlement.
This ordering prevents a delayed global broadcast from interrupting work admitted after the stop
request. A provider panic returns as the same correlated failure completion instead of wedging the
lease.

Manual prompt preparation follows the same admission rule. The TUI sends a correlation-free intent
and binds its editor, delivery, and parallel-mode context only after core accepts it. Core assigns
the correlation, permits one preparation at a time, and drops stale or duplicate completions. The
TUI still verifies the accepted workspace and unchanged draft before applying the prepared result.
Cancellation invalidates the background worker permit but retains the physical single-flight lease
until exact settlement. Preparation rechecks that permit after blocking reads and immediately
before bootstrap stage, promotion, and task-intake commit, so an invalidated A→B→A request cannot
overlap a newer mutation. Worker panic is reduced to an exact rejected completion.

Active-turn steering uses the same authority boundary. Core admits only an exact active
submission/thread/turn identity, assigns a correlation rooted in that submission, starts one
provider worker, and drops stale completions. The TUI owns only the confirmation modal and the
editor revision needed to clear an unchanged draft after success. A terminal turn event does not
invalidate an already accepted steer, but a conversation identity transition does.

`ConversationRuntimeSnapshot` is the single process-local authority projection for the active-turn
phase and workspace, approval request/decision/review, auto-follow budget/pause/phase, and post-turn
evaluation/route state, including the accepted planning-handoff provenance. The mutable authority
lives only inside the conversation feature reducer.
`ConversationViewModel` retains one private immutable copy of that snapshot and replaces it
atomically from a Core outcome; it has no parallel set of semantic fields or transition methods.
The adapter installs the outcome snapshot before reducing its presentation events and retains the
prior snapshot only as immutable transition input for terminal facts such as the just-finished turn
workspace or id.

Approval decisions are also core-owned and single-flight. Core admits a decision only for the
current pending approval on the active turn, owns its submitting and submitted states, and prevents
duplicate provider submissions. Approval identity is the full `{approval_id, server_request_id}`
pair: a same-label request from a newer server exchange cannot be cleared by an older resolution,
and a duplicate exact request cannot erase an in-flight decision lease. Composition performs the
provider call and returns its correlated completion. The TUI owns only the approval modal
projection and retry status copy.

Approval review stream updates are persisted through a Core-owned serial effect queue. Each write
is correlated to the exact turn, workspace, thread, and review; composition performs the existing
idempotent Review Center write off the TUI thread. Late failures are shown only while that
conversation identity is still current, so an older write cannot add an error to a new conversation.

A defensive pull request review starts one time, when the user registers a pull request from its
creation offer. The offer service claims the review in its journal before the start, and composition
runs `PrReviewService` on a worker, so the kernel thread reads no credential, Git state, or network.

An accepted post-turn completion updates the core planning-runtime projection in the same
correlated dispatch. Core normalizes the evaluator's pause, budget, stop-rule, and continuation
permit inputs from the current conversation authority rather than trusting a TUI projection. Its
route request is internal to `NativeClientRuntime`: composition checks the Core-owned stop
gate, offers the exact prompt to the private parallel control-plane at most once, and re-enters Core
with the same correlation and one typed `ParallelConsumed | AutoSubmit | NoContinuation`
resolution. The host reads the auto-follow authority of the thread that awaits the route
(`post_turn_route_runtime`), not the shown snapshot. For `AutoSubmit` the host submits the follow-up
through `SubmitAutoFollowTurn`; Core builds the turn from the remembered turn options and planning
handoff of that thread and reports `AutoFollowTurnSubmissionResolved`. Only the final settled event
reaches the TUI, and only for the shown thread. A stale, duplicate, policy-superseded, or ABA route
cannot submit an auto-follow prompt or revive parallel work. TUI conversation state does
not retain a second planning-runtime copy or continuation gate. Disabling parallel routing settles
a parallel-only evaluation, but preserves an exact in-flight evaluation when the independently
configured single-session auto-follow budget can still consume its result.

Session rename is also core-correlated and single-flight. The TUI enters pending state only after
Core returns an accepted admission with the exact correlation; typed active/catalog/conversation
rejections start no provider effect and preserve the editor draft. A successful provider
acknowledgement updates the matching catalog row, loaded conversation title, and stream identity
before the TUI receives the accepted catalog and stream projections. Catalog loads and same-thread
conversation loads requested during that mutation are retained and started after it settles, so an
older read cannot restore the previous title. Core drops provider completions that do not match its
full active correlation. The TUI always applies semantic projections from a completion already
accepted by Core; only settlement of the local editor draft, pending feedback, status, and selected
row requires the exact locally admitted correlation.

## State Authority

| State | Authority |
| --- | --- |
| cursor, modal, overlay, editor buffer, selected row | inbound adapter |
| session/conversation lifecycle, active turn, approval, auto-follow/post-turn, in-flight effects, stream reduction | core |
| parallel wake/effect ordering and stale-completion guards | application control-plane |
| task/direction/queue authority, leases, session records, delivery claims, the outcome of a handed attempt | SQLite-backed stores |
| eligibility, capacity, retry, validation, stale-event decisions | domain |
| delivered frame, transcript viewport trust, frame receipt, terminal recovery | terminal transaction/adapter |
| proposed (plan 65): works, decisions, attempts, receipts and lines that cross repositories | Gateway user ledger |

The last row is a contract, not shipped behavior. The Gateway decides **what is wanted** across
repositories; each repository kernel decides **how it runs and what was verified**, and reports results
as events. The rules of that loop belong to domain and application services, so a Gateway handler only
receives a request and calls the inbound port. The types are `domain::akra_work`, the ports are `AkraWorkHostPort`, `AkraWorkStorePort`,
`AkraWorkKernelPort`, `AkraWorkCodePort` and `EngineSettingsPort`, and `tests/fixtures/akra_work_contract_v1.json` holds the sample messages that
the Rust and Desktop tests share. See [plan 65 §4.1](../plan/65-borrowed-context.md#41-누가-무엇을-가지는가).

State that affects an invariant or must survive restart cannot live only in TUI state. Rendering or
focus state should not be promoted to domain authority. Adapter-local presentation state must not
duplicate semantic lifecycle or in-flight-operation authority already owned by Core. Terminal
delivery state describes what the host terminal actually accepted and therefore must not be
inferred from a successful client-state transition alone.

`NativeTuiApp` is a private host aggregate with exactly four typed slices: shell-local presentation,
conversation projection/composer state, planning presentation, and runtime capabilities. It has no
flat semantic fields and exposes no `Deref`, `AsRef`, or mutable aggregate escape. Conversation
snapshots have already passed Core correlation checks when the TUI receives them, so the adapter
projects them directly instead of retaining a duplicate conversation pending gate.

Shell-local session catalog, selection, overlay, and exit-confirmation fields have one
writer: `reduce_shell_chrome`. Core snapshots and domain-derived browser selections enter as typed
projection events; controllers cannot assign those fields directly. The shell reducer module is
crate-private, and a Rust AST guard rejects field assignments, mutable borrows, whole-state
replacement outside the dispatch seam, and non-exhaustive event routing.

Production terminal/frontend code cannot borrow `NativeTuiApp` from `ShellRuntime`. The runtime
returns one sampled projection and owned `FullscreenShellFrameModel` values, then accepts only a
typed `FullscreenFrameRenderReceipt` plus narrow failure cleanup. `app()` and `app_mut()` remain
test-only fixtures. Architecture tests pin the four-slice
field ledger, reject aggregate-reference and trait escape hatches, and reject reintroduction of the
retired duplicate correlation gates.

## Planning Boundary

```text
inbound adapter
  -> application/service/planning
  -> application/port
  -> adapter/outbound/{db,filesystem,app_server}
```

The private SQLite store is authoritative. Planning workspace files are operator-editable details,
prompts, staged drafts, exports, and recovery evidence. Accepted changes use revision-aware
validation and mutation; hidden worker output never writes SQL or protected planning files directly.

Planning setup, Planning Doctor, and reset-failure recovery share the existing Core planning-runtime
refresh effect. One application inspection use case reads one coherent aggregate workspace record
for either present or absent state, then returns one runtime projection together with a Core-owned
doctor snapshot; the TUI does not perform a second workspace inspection. Core owns generation and
active-correlation state in one planning-runtime coordinator. Only the exact correlated effect
completion can settle that coordinator; post-turn and generic projection writers cannot impersonate
an init, doctor, or reset-recovery result. A newer same-workspace writer explicitly supersedes the
in-flight read and schedules a replacement inspection, so the old successful read cannot overwrite
the writer projection or complete the operation. The TUI keeps typed
`Idle | Loading | Ready | Failed` presentation state and the exact init, doctor, or reset-recovery
operation plus a presentation revision captured when that operation starts. Rebinding a replacement
inspection changes only its correlation and preserves that initial revision. Stale, duplicate, ABA,
closed-overlay, workspace-drifted, or newer-UI-intent completions cannot choose a setup branch or
replace status. Inspection failures remain distinct from an absent workspace, and reset recovery
preserves both the reset error and any inspection error.

Planning reset has one Core-owned coordinator. Core assigns a monotonic correlation containing the
exact workspace, the reset target, and the confirmation. Repeating that exact reset coalesces without
starting another worker; a different reset is reported as busy. Composition executes provider work
off the kernel host thread and converts panics into exact correlated error completions. These workers
use the shared redacting panic boundary, so a provider panic payload is not emitted to stderr. Only
that exact completion settles the coordinator. Stale, duplicate, workspace-drifted, target-drifted,
and ABA completions cannot present a result.

A maintenance draft promotion must still match its staged planning revision and its hidden
active-file baselines before any active write. It writes only the files exposed by that editor,
preserves hidden result output in the authority document commit, commits active documents and
structured authority through one SQLite revision transaction, and returns the committed revision so
newer edits can promote again without conflicting with their own previous commit. Production uses
that private authority for Git workspaces (and for all workspaces on Windows). Legacy plain Unix
workspaces stay file-backed so existing files are not silently replaced without an adoption
migration; revision-bound maintenance staging fails closed there before it mutates accepted
authority.

This is process-local Core correlation, not store-wide idempotency. Generations are not persisted,
do not yet carry repository incarnation, and do not promise exactly-once execution across process
restart; durable revision and task-token validation remain the application/store boundary's guard.

`AKRA_HOME` must resolve to a trusted absolute root. SQLite database and sidecar files are private,
regular, single-link files. Repository identity is bound to a private incarnation marker so a
reused checkout path cannot silently adopt an earlier repository's authority.

Each executable sets the locations of the authority home, the Codex home, and the Gateway profile once at its
start (`akra_ade::install_runtime_roots`, `crates/platform/src/runtime_roots.rs`). Code that reads an unset location gets an
error; there is no fallback to the real home or to a temporary folder.

## Parallel Boundary

```text
TUI intent
  -> NativeClientEvent
  -> composition-private application control-plane handle
  -> domain decision
  -> durable store / effect runner
  -> private completion mailbox
  -> exact control-plane reduction / projection
  -> core snapshot / TUI rendering
```

The current control-plane is a mutex-serialized synchronous facade. It provides one application
writer, effect accounting, stale-completion dropping, wake coalescing, durable backpressure, and a
single projection source. Do not add a mailbox actor, raw parallel service owner in TUI/core, or a
second dispatch queue without revisiting that decision.

Every asynchronous control-plane launcher uses one panic-redacting completion worker. Success,
ordinary failure, inactive-epoch rejection, and panic each produce exactly one terminal completion
with the original workspace, epoch, and effect identity. Only that exact identity may clear the
in-flight ledger; stale, duplicate, and ABA completions are presentation no-ops. The outer parallel
agent worker follows the same rule and converts an unexpected panic into one redacted
`StreamFailed` worker event. A failed wake or tick invalidates the possibly mutated projection and
must complete an exact supervisor refresh before dispatch can resume. A failed first entry closes
its epoch and cancels partial durable dispatch state; a failed re-entry preserves the already-on
mode but still requires a fresh projection.

Periodic pending-dispatch polling is admitted by that facade but reads durable authority only in
the effect runner. The runtime assigns a monotonic operation correlated to the exact workspace and
epoch, keeps one poll in flight, and coalesces later ticks. Only the matching completion may start a
wake or follow-up tick; disable, workspace switch, duplicate, and ABA completions are dropped.
Read failures preserve the current projection and the next scheduled tick remains a retry.

Post-turn continuation reuses the queue-head fact from the exact runtime projection accepted with
the completed evaluation; it does not reread planning authority while holding the facade. Durable
dispatch enqueue and cancellation also run only in effect-runner workers. The runtime serializes
them with monotonic operation/workspace/epoch correlation, preserves refresh then queued-wake then
pending-poll priority, and coalesces enqueue intent by workspace, epoch, and canonical durable
trigger even while its first worker is running. Slot-capacity and task-intake requests therefore
share one durable task-intake mutation. Cancellation runs for the exact closed epoch ahead of
queued enqueue work. A current cancellation failure is shown in workspace status. Any failed
cleanup enters a bounded unsettled-cleanup ledger with its original operation, workspace, epoch,
command identity, and error. This application-owned ledger is the only authority for unsettled
cleanup state. Its typed owned presentation projection retains the matching global runtime notice
independently of conversation Loading/Failed state. A global-notice presentation event has no payload;
the kernel host then reads the projection and sends the oldest notice to its clients as the parallel
status. It does not copy the ledger. Retrying the exact correlation schedules the original cancellation
through the control-plane effect runner. The kernel host's control-plane pulse
retries the oldest unsettled exact correlation at its existing bounded interval, independent of
conversation Loading/Failed state. Active replacement-epoch work keeps refresh, queued wake, then
pending-poll priority; one bounded deferral gives cleanup the next idle pulse before another normal
cycle, so neither lane starves. Cleanup cadence is independent of pending-poll cadence, and mutation
coalescing keeps the retry single-flight. Success settles the ledger entry. The status then shows the
next unsettled cleanup, or that the cleanup is settled.
Other late or ABA completions remain diagnostic-only.

Pool mutations also take a repository-scoped OS lock. Every allocation gets an unguessable exact
generation carried through leases, sessions, events, delivery, and cleanup; delayed events compare
that generation before mutation. SQLite remains authoritative on every supported platform.

Supervisor inspection projects bounded session detail for every live pool lane instead of only the
currently selected session. Each detail row remains keyed by exact slot/session identity and is
sorted and deduplicated before presentation. Optional agent profile lookup adds display name and
role to the roster at the application boundary; lookup failure leaves those fields unknown. The
TUI joins pool, roster, session detail, and distributor state by those identities and surfaces a
disagreement as `DESYNC`; rendering never reads Git, GitHub, SQLite, or profile storage.

Post-merge validation follows the same ownership direction. `PrValidationRecord`, attestation,
check contract, findings, schedule, and lease identity are domain facts. The application scheduler
is the sole polling and remediation-admission owner; it claims due records through the planning
authority, calls the GitHub outbound port without holding a slot lease, and correlates an actionable
finding with one ordinary Planning Queue task. SQLite persists records and exact poll leases, while
CLI, TUI, and Admin consume narrow application projections. Admin request handlers and widgets never
own scheduler cadence or call the GitHub/SQLite adapters directly. Repository-local mode is typed
`off | observe | remediate`; the safe default is `observe`.

Rollout evidence uses a separate application-owned read model. The filesystem
`PrValidationRolloutEvidencePort` supplies bounded collector documents; the
`PrValidationRolloutEvidenceQueryService` validates schema, repository/base, generated time,
content identity, and freshness before exposing `PrValidationRolloutEvidenceQueryPort` to inbound
surfaces. It preserves historical and independently actual Fast Gate metrics as different typed
snapshots, and it never treats a missing sample as zero. The optional
`PrValidationRolloutEvidenceStorePort` persists only validated/redacted DTO JSON plus minimal
identity and collection metadata. SQLite retains 64 snapshots, uses an exact collection lease/CAS,
and orders bounded pages by generated time and artifact SHA. Raw GitHub payloads, provider error
strings, credentials, and local artifact paths do not cross that port.

Admin bootstrap receives only the latest compact evidence summary. The authenticated evidence API
loads at most 20 history rows on demand, while SSE carries only a monotonic evidence revision and
cursor-reset invalidation. Reconnect, duplicate, and regressed revisions force or preserve an
authoritative snapshot instead of replaying browser-owned state. Durable reads recalculate the
48-hour freshness decision on every process, successful recollection supersedes transient failure
ordering without erasing the failure observation, and a store/source failure falls back to the last
valid read-only projection without taking down the parallel control plane.

Post-turn mutation captures continuation and parallel-epoch permits. Long work stays outside their
bounded commit sections; an invalidated permit may still produce diagnostics but cannot change task
authority or enqueue delivery.

## Delivery and Process Boundaries

Parallel acquisition freezes the configured push remote, credential-free canonical GitHub URL,
repository/visibility, integration branch, fetched base, source SHA, and ordered reviewed range.
Remote or review drift fails before the corresponding mutation.

Host-owned Git operations:

- pin absolute native executable paths, require trust for Git helpers, allow Codex trust failures
  unless strict opt-in is enabled, and clear inherited Git execution/routing controls
- disable hooks, fsmonitor, signing, replacement objects, lazy fetch, prompts, and external diff
- audit effective repository/worktree configuration by key name before mutation
- reject executable filters/drivers, unsafe worktree redirection, alternate refs, external tools,
  special paths, oversized changes, unmerged entries, and hidden dirty submodule state
- use isolated credential-free network configuration and a separately verified API identity

One process runs the decision loop of a repository. Composition prepares the private planning
runtime directory and passes it to `RepositoryKernelLockAdapter`
(`crates/outbound/src/adapter/outbound/filesystem/kernel_lock.rs`), which holds an OS file lock on `kernel.lock`
there; linked worktrees resolve to the same directory. `build_kernel_for_workspace`
(`src/composition/repository_kernel.rs`) takes it before assembling the runtime. Dropping the
kernel releases it after the host thread ends; a legacy owner still blocks a second writer.

`akra-gateway` holds a `RepositoryKernelRegistry` (one kernel per repository). The registry lock
covers only the map lookup; each repository entry has its own lock, so a slow kernel start blocks
only attaches to the same repository. The kernel workspace is the primary checkout of the repository,
whatever worktree attached first; an attach from inside the parallel pool (slot worktrees) is
refused, and so is an attach to a repository without a primary checkout (a bare repository, or a
primary checkout without `.git`), because its pool location would follow the attaching worktree. The Gateway session routes `akra/kernel/*` to `src/adapter/inbound/gateway/kernel.rs`. A
per-connection task handles kernel requests in order and sends the answers through the connection
outbox, so the read loop keeps relaying app-server messages while a kernel call waits. Kernel calls
run through `spawn_blocking` with deadlines (attach 60 s, command and query 10 s; error `-32013`).
One event thread per attached connection forwards events; detach and re-attach detach the client in
the host and join that thread before they answer. The host thread keeps the parallel state
(`ParallelHostView`: mode, last supervisor snapshot, status text) from parallel control events and sends
it whole when it changes; it sends the planning projection when the core snapshot changes it. While a
client is attached the host refreshes the supervisor view, and the first
attach runs one `InspectSupervisor` that does not change the pool, unless one ran in the last 60 s.
When parallel mode turns off it drops the last supervisor snapshot and, with a client attached,
inspects again. Parallel events of another workspace are ignored.

Gateway 시작 시 자동화 후보 복구도 같은 repository entry와 OS 잠금을 사용한다.
후보는 authority 홈별 private SQLite에 저장하며, 기존 Git 신원과 대표 checkout을
생성 없이 검사하고 잠금 뒤 다시 확인한다. 미완료 개입·수준 변경을 복구한 다음
현재 명시적 선택과 정책이 Gated 이상일 때만 client 없는 runtime을 만든다.
이 목록은 실행 허가를 보관하지 않으며, 한 후보의 실패는 다른 후보를 막지 않는다.
등록 순서와 실패 계약은 [이슈 자동화 재시작](issue-automation-restart.md)에 정리되어 있다.

On shutdown the Gateway calls `RepositoryKernelRegistry::shutdown` before it stops the upstream
app-server: each kernel closes its parallel automation epochs, joins its host thread, and releases
its lock, even while sessions still hold the registry. Every 30 s the Gateway also unloads kernels
that had no attached client and no remaining work for 10 minutes, in the same order, so the
repository lock is free for the next owner; the next attach builds the kernel again.
`NativeClientRuntime::has_remaining_work` defines remaining work: a busy thread session or planning
work in flight in core, or parallel mode on, an open epoch, a control effect in flight, or a running
dispatch worker thread in the parallel control plane. Kernels built by
the Gateway connect their app-server adapter to the Gateway upstream: `AppServerTransport::GatewayProxy`
spawns `codex app-server proxy --sock …` and `crates/outbound/src/adapter/outbound/app_server/proxy_transport.rs`
speaks WebSocket over its stdio, mapping one text message to one JSON line, so the line-based
connection code stays the same. The proxy handshake has a 10 s deadline, and the stderr reader starts
before it.
The native CLI still uses `AppServerTransport::GatewayRelay` for blank conversation creation,
listing and reading. Its child `akra __gateway-app-server-relay <endpoint>` copies bytes between
stdio and the profile's Gateway endpoint; the Gateway app-server session carries the conversation
traffic. The kernel protocol does not carry that stream. The separate `__gateway-daemon` child
starts the bundled Gateway when there is no companion executable. Neither is an operator command.

Dropping `NativeClientRuntime` closes every parallel automation epoch first. The kernel drops the
runtime on its host thread, so the epochs close before the lock is released. Worker threads of the
old runtime then stop at their next epoch check:

- a dispatched worker does not start its slot turn and returns the slot, fenced by its lease
  generation;
- a distributor enqueue commits only inside an open epoch;
- the planning refresh after a slot turn applies its result only while its epoch is open, through a
  continuation permit bound to the epoch.

A slot turn that already started runs to its end and then changes no queue. The saved parallel mode
setting does not change.

Subprocesses use `crates/platform/src/subprocess.rs`. Linux uses process-group plus bounded `/proc` descendant
containment, Windows uses a kill-on-close Job, and other Unix targets guarantee only process-group
containment. Same-user hostile racing remains outside the filesystem-only threat boundary.

## Transcript Privacy Projection

The app-server protocol adapter projects the user messages of a loaded thread. It recognizes only
Akra's exact generated main-session prompt document and maps it back to the final operator
`user-prompt`, preferring a nested manual-intake `original-user-prompt`. Unrecognized or malformed
text is preserved. Internal execution, reporting, and task-authority sections never become transcript
messages or session-preview copy.

The fullscreen TUI was removed in #3553. Its old design is in
[TUI Layered Architecture](../design/07-tui-layered-architecture-and-aesthetic-contract.md).

## Forbidden Directions and Gates

- `domain` must not import application, core, adapters, runtime, or IO frameworks.
- `application` must not import core, TUI, HTTP, Telegram, or concrete outbound adapters.
- `core` must not import inbound UI/transport types or concrete outbound adapters.
- Production inbound adapters must not import `application/service`; they enter through inbound
  ports, core contracts, or domain values.
- Clients must not bypass core/application command gates for planning or parallel mutation.
- Outbound adapters must not encode domain policy.
- General Kernel events, the kernel protocol, Gateway code, and the Issue Core contract
  (`issue_core_port`: read shared copy, publish) must not reference the Evidence Vault restore
  contract (`evidence_vault_port`). Restore plaintext and key types have no `Serialize` and must
  not enter general Kernel events or Gateway responses. Restore needs a `VaultUserConfirmation`
  built on the local confirmation path. Only the dedicated Desktop restore transport encodes
  authorized title/body text for its protected window; it never serializes a key.
  `FakeIssueWorkAdapter` is the in-memory implementation; the real one is
  `EvidenceVaultRestoreService` below.
- The same general surfaces must not reference the raw issue snapshot contract
  (`issue_snapshot_port`, implemented by `GithubIssueSnapshotAdapter` through `gh api graphql`).
  `IssueRawFields` has no `Serialize` and a redacted `Debug`; a remote copy leaves the trusted path
  only through `IssueSnapshotResponse::verified_shared_copy`, which needs the approved copy's
  versioned field hash (`IssueFieldHash`). The adapter keeps no cache: a failed remote read is an
  error.
- `JiraIssueSnapshotAdapter` implements the same snapshot contract for one Jira Cloud site (REST API
  v3 through an injected GET function; the caller owns the login). The stable IDs are the cloud ID,
  project ID, and issue ID. The raw body is the ADF description converted to Markdown; a node outside
  the supported subset stays in the text as `[unsupported: <type>]`. `issue_field_requirement_port`
  reads the required fields of the issue's project and issue type from the edit metadata: supported
  fields become `IssueFieldRequirement`, the others are listed as unsupported. The Jira
  draft service (`src/composition/jira_draft.rs`) uses it.
- `JiraIssueUpdateAdapter` implements `issue_update_port` for the same Jira Cloud site and runs
  behind `IssueJournaledPublishService`; Jira has no journal or approval logic of its own. The
  compared body is the Markdown form of the description (`JIRA_BODY_REPRESENTATION_VERSION` 1):
  the reader escapes Markdown syntax found in Jira text and does not depend on mark order, text
  node splits, or attributes outside the subset. A body is written only when its ADF form reads
  back as the same Markdown; a body with an `[unsupported: <type>]` place, an unclosed mark, or
  `\r` is refused before any remote call. The same applies to a form that Jira refuses: a `code`
  mark with a mark other than `link`, a heading in a list item, or an empty list item. Before the
  write the adapter checks the cloud ID, the
  edit metadata (`summary` and `description` must be editable), and the current description; an
  unsupported node or mark there refuses the write, because the write would remove it. The write
  is one `PUT /rest/api/3/issue/{id}` with `summary` and `description` only, sent once through an
  injected function, and the answer is a re-read of the issue. Jira has no conditional update, so
  the same read-to-write race remains. A refusal before the `PUT`, and a 400, 401, 403 or 404
  answer to it, ends the intent as `abandoned` and gives the user the reason; the remote is
  unchanged. A lost answer stays in `needs_confirmation`. The Jira
  draft service (`src/composition/jira_draft.rs`) uses it.
- A board field write (`issue_board_field_port`, implemented by `GithubIssueBoardFieldAdapter`) is a
  separate operation from an issue body write: it needs an `IssueWriteApproval` with
  `IssueWriteOperation::BoardField` for the same issue. The adapter re-reads the issue's project
  items, then sends one `updateProjectV2ItemFieldValue` with one project, item, field, and option
  ID. Issue collection (`src/composition/issue_collection.rs`) uses it.
- An issue title and body write goes through `IssueJournaledPublishService`
  (`application/service/issue_publish_journal`). It sends the text of an `IssueValidationPassed` only
  when the `IssuePublishApproval` matches the target, the field hash of that text, the policy version,
  and the template version; a mismatch is `Refused` with no remote call. It then reads the remote
  through `issue_snapshot_port`; a field hash other than the edit basis is `Conflict` with no write.
  The write is `issue_update_port` (`GithubIssueUpdateAdapter`, one GraphQL `updateIssue` with the
  issue ID, title, and body; no create, comment, attachment, or board field). GitHub has no
  conditional update, so a race remains between that read and the write: an edit made in between
  is overwritten.
- Before that write the service saves an `IssuePublishIntentRecord`
  (`domain/issue_publish_intent`: target, previous field hash, approved field hash, pending Vault
  record fields; no text) through `issue_publish_intent_journal_port` before the write. The file
  adapter (`IssuePublishIntentJournalAdapter`) keeps one JSON line per intent in
  `issue-publish-intents.jsonl` in the repository runtime directory, replaces the file atomically,
  and treats a broken line as an error. States: `recorded` -> `sent` -> `confirmed` or
  `needs_confirmation`; `conflict`, `held`, and `abandoned` send nothing. A publish is `confirmed`
  only when the write answer and a re-read both equal the approved copy, or, after a lost answer,
  when the re-read does. An issue with an unresolved intent gets no new write: a duplicate publish
  returns `AlreadyPending`, and `reconcile` (startup and user re-check) only reads. The user ends a
  `needs_confirmation` intent with `abandon`. Restorable spans are saved to the Vault under
  `VaultRecordBinding::PublishIntent` first; without a key or after a failed save the publish is
  `held` until the user repeats it with `shared_copy_only`. `finalize_restore_link` rebinds the
  records to `ConfirmedVersion` only for a `confirmed` intent. Composition builds it in
  `build_issue_drafts`.
- The inbound caller is `IssueDraftPort` (`application/service/issue_draft`), served by the Gateway
  as `akra/issue/open`, `preview`, `publish`, `recheck`, and `abandon` on host `local`. A client
  sends the local title, body, and sensitive spans (UTF-16 offsets); the service masks, runs the
  publish gate, and returns the shared copy, the markers that stay, per-field errors, and an
  approval value (shared copy hash, policy version, template version). `publish` masks and reads
  the policy and template again, so an approval of other text or of an older policy or template is
  `refused` with no write. `preview` runs the required-convention gate only; `publish` runs
  `gate_issue_publish_with_code_validators`, so a required code validator that does not pass
  blocks the write. These requests carry text before masking, and `open` returns the remote
  text as the edit start: the Gateway keeps both out of the session recording. A publish with a
  restorable mask first seals the masked spans in the Vault with
  `EvidenceVaultUnlockService::sealing_key`, and the service finalizes the restore link when the
  publish is `confirmed` (also on a later `open` or `recheck`). When the key store or the Vault
  save fails, the publish is `held` until the user repeats it with `sharedCopyOnly`.
- The issue policy (`domain/issue_policy`) comes only from `IssuePolicyService`. An invalid or
  unreadable policy file is `IssuePolicyBlocked`; callers must not replace it with the built-in
  policy. See [configuration](./configuration.md#issue-policy-file).
- `evidence_vault_port` also holds the Evidence Vault store contract (`EvidenceVaultStorePort`).
  `FilesystemEvidenceVaultStoreAdapter` writes one record file for each scope (local project,
  issue, field, publish intent or confirmed version) with ChaCha20-Poly1305 from `ring`. The record
  keeps the format version, key identifier, nonce, and ciphertext; the scope is authenticated as
  associated data. The caller supplies the key and the vault root; `build_issue_drafts` wires it to
  `$AKRA_HOME/evidence-vault` for the issue publish path.
  Bound-record writes use `begin_binding`: a full-issue process-shared lease, immutable title/body
  generations, and a CurrentVersion ciphertext CAS. Publish records its expected pointer before
  the remote write; reconnect keeps the reviewed source version and full mapping; backup preserves
  readable local bindings under the same lease. See [atomic binding contract](./evidence-vault-bindings.md).
- The Vault key lives in the OS key store behind `VaultKeyStorePort` (`OsVaultKeyStoreAdapter`,
  `keyring` crate; `FakeVaultKeyStoreAdapter` for tests). `load_key` is read-only;
  `get_or_create_key` coordinates first creation using a private SQLite intent at a stable OS
  user path, a generation check, and a full fingerprint readback. Unresolved creation holds
  without resending a candidate; see [key initialization](./evidence-vault-key-initialization.md).
  `EvidenceVaultUnlockService` is the only owner of the `VaultGrantLedger`, which makes a
  `VaultUserConfirmation` only from a live grant bound to one issue and one viewing
  session. See [evidence-vault-unlock.md](./evidence-vault-unlock.md) for failure states, key-loss
  recovery, and protection limits.
- `EvidenceVaultBackupService` exports bound records and the device key wrapped under a user-held
  recovery key (`EvidenceVaultBackupPort`, `FilesystemEvidenceVaultBackupAdapter`), and imports
  them only with that key, a user approval, and an approved local project. See
  [evidence-vault-backup.md](./evidence-vault-backup.md) for the archive format and limits.
- `EvidenceVaultRestoreService` (`application/service/evidence_vault_restore`) implements the
  restore contract. A restore request carries the confirmation and the record key from a live
  unlock grant. The service reads the latest published copy through `issue_snapshot_port` before
  every restore and keeps no copy. The binding is the `VaultRecordBinding::CurrentVersion` record
  of the issue (the name of the bound version, written last by `finalize_restore_link` and by a
  reconnect) plus one `ConfirmedVersion` record for each field (a bundle of marker, byte position,
  and plaintext). A value is returned only when the field hash of the latest copy equals the bound
  version and each marker is at its stored position. Any other result is a `VaultRestoreHold`
  without plaintext: `LatestReadFailed`, `NotBound` (another project, server, repository, or
  issue), `PublishedCopyChanged`, `MarkerMoved`, `MarkerDuplicated`, `MarkerMissing`. A reconnect
  (`review_reconnect`, then `reconnect`) works only on an issue that has a binding; it commits the
  user-approved marker positions to the reviewed field hash and refuses when the copy changed after
  the review or the local binding changed. Only the identical whole approval is an idempotent retry.
  Unapproved markers stay as marker text. Records of earlier versions are not deleted.
  The Desktop local native helper enters through a dedicated application inbound port. It owns
  viewing and separate binding-write confirmations, the original review and grant, and a single
  reconnect followed by a final restore. A commit gate and cancellation share the session state
  boundary; terminal and uncertain writes are not automatically retried. No general Gateway restore
  RPC is added. See [Desktop restore window](./evidence-vault-unlock.md#desktop-restore-window) for
  execution-profile, platform, and plaintext-surface limits.
- Issue validation is the pure rule `domain/issue_validation::validate_issue`. Draft validation and
  the publish gate (`application/service/issue_validation`) both call it. Only that rule builds
  `IssueValidationPassed` (private fields, no `Deserialize`); an external write must use the text
  of a passed result, and a failed or absent validator blocks the write, not reads or local edits.
- `mask_issue_text` (`application/service/issue_masking`) is the only path from local issue text to
  an `IssueSharedCopy`. Removed values leave it in no output; masked plaintext leaves it only as
  `VaultPlaintext`. Callers write drafts, autosave, and Vault entries from its result only.
- The LLM draft review (`application/service/issue_review`) builds the model input from an
  `IssueValidationPassed` and parses the reply into `IssueReviewSuggestion` values. It cannot publish,
  restore, or build an `IssueValidationPassed`. An applied suggestion is a local draft that must pass
  `mask_issue_text` and validation again.
- The issue template convention (`domain/issue_template`) comes only from `IssueTemplateService`.
  A missing, unreadable, or invalid template and an unsupported required input are separate
  results; callers must not treat them as "no requirement". A draft keeps the template version
  (content SHA-256), and `issue_publish` refuses an approval that has a different version.
  On Windows, the template-specific reader pins local repository paths, verifies file identity
  and ACLs, rejects reparse points and hard links, and retains the 1 MiB UTF-8 limit. It does not
  enable the generic planning/Vault filesystem adapter. See
  [Windows issue templates](./windows-issue-templates.md).
- User code validators run only through `application/service/issue_code_validator`. The input is an
  `IssueValidationPassed`; the command and content hash come only from the user policy file.
  `gate_issue_publish_with_code_validators` blocks publish when a required validator rejects or
  does not run. `SandboxedIssueCodeValidatorRunnerAdapter` selects the macOS sandbox-exec,
  native Linux bubblewrap, or Windows LPAC profile. If the host cannot establish the required
  isolation, the adapter returns `IsolationUnavailable` before validator code runs.
  [Supported profiles and detection](../design/08-issue-validator-platform-sandbox.md).

Verify boundary-sensitive changes with:

```bash
. "$HOME/.cargo/env"
cargo test --test architecture_boundaries
cargo fmt --all -- --check
cargo test --locked
```

Run `bash scripts/check_native_pr.sh` for broad native changes.


### V2 프로젝트 맥락의 공통 계약 (M1, #4560)

`domain/project_context.rs` 는 값만, ports 는 입출력만 정의한다. 조립은 `composition/project_context.rs` 하나이다 (M18, #4590).
잠금은 M7 의 상태, M16 의 상태, 색인, 장부의 순서로만 잡는다.
원본 읽기 port 의 아이템 id·이전 페이지·작업 폴더 계약은 별도 워커 범위이며 여기서 바꾸지 않는다.
`Said.readPieces/projectCandidates/projectId`, `SayRequest.projectId`, `WorkView.bots`, `Decision.borrowed` 는 없으면 예전 JSON 과 같은 바이트로 직렬화된다.
새 장부는 기본 OFF 이다. 상태, 켜기, 목록만 OFF 에서도 허용하며, 나머지는 알려진 method 의 Disabled 응답이다. OFF 의 목록에는 조각이 없다.
`akra/context/*` 와 plan 22 장부는 그대로 둔다.

| 후속 이슈 | 계약과 미리 등록한 자리 |
| --- | --- |
| M2 #4561 | `ProjectContextStorePort` (`add_projects` 는 없는 프로젝트만, `configure` 는 잠금을 더하기만), `sqlite_project_context_store.rs` |
| M3 #4562 | `TalkIndexPort`, `IndexedTalk/TalkCheckpoint`, 높을수록 좋은 `TalkMatch.score`, `sqlite_talk_index.rs` |
| M4 #4563 | `Project/Piece/PieceAuthor`, `project_context/rules.rs` |
| M5 #4564 | `ProjectPlace`, `TalkSourcePort` (Codex 의 말), `ProjectPlacesPort` 와 `project_places.rs` (폴더에서 프로젝트), 없어진 폴더의 `Talk.repository` (`RepositoryAddress`) |
| M21 #4585 | `TalkProvider::Claude`, 기존 `claude_cli/host/`; 원본 port 는 별도 워커 |
| M16 #4586 | `ListedProject`, `ProjectPlacesPort`, `ReadProgress/TalkCheckpoint/ForgottenProject`, `set_reading`, `ProjectContextStorePort::add_projects/save_progress`, `project_context/collect.rs` |
| M17 #4587 | `PROJECT_METHODS` 와 요청/응답, `gateway/project_context.rs`, `cli/project.rs`. CLI 는 `grantedProjects` 를 비우고 폴더의 프로젝트를 `currentProject` 로 보낸다 |
| M9 #4568 | `FindRequest.grantedProjects`, `FindResponse/ProjectCard/ReadPiece/ProjectCandidate`, `PutPieceRequest.covers/currentProject` 와 `AskPerson`, 고른 프로젝트 `Said.projectId`, `AkraWorkHost` 연결 자리 |
| M10 #4569 | `Piece.ask/Decision.borrowed`, `AkraWorkHost` 연결 자리 |
| M11 #4570 | `LendRequest.grantedProjects/LendResponse`, `DotThrowService` 연결 자리, `WorkView.bots` 채우기 (`host/conversation.rs`) |
| M19 #4588 | `PutPieceRequest.covers` 와 `AskPerson`, `LookService` 연결 자리, `akra_work/give_back.rs` |
| M6 #4565 | `projectContext.ts`, `Said.readPieces/projectCandidates`, `SayParams.projectId`, 구조 보기의 `WorkView.bots` 와 `akra/project/lends`, 기존 `renderer/akra/` |
| M15 #4589 | `ListedProject`, `project_context_stale`, `ContextStatus/ReadProgress/ConfigureRequest/SetReadingRequest/LockRequest/ForgetRequest/ClearIndexRequest`, 단계마다의 본보기 `progressByPhase`, Desktop 빈 파일 |
| M7 #4566 | `ProjectContextPort`, `project_context/find.rs` 와 `pieces.rs`. M4 의 규칙으로 허용 목록을 계산하는 한 곳 |

봇 시험은 `akra_ports::test_utils::project_context::FakeProjectContext` 하나를 쓴다.
test-support 에서만 존재하며, 정한 결과와 빌림·넣은 조각을 기록한다. 운영의 허용 목록과 순위 판단을 대신하지 않는다.
`lend` 는 허락이 필요한데 없는 조각을 뺀다. 부르는 쪽이 묻는 흐름을 시험할 수 있다.

`ReadPiece.kind/status` 는 읽은 종류와 출처의 확인 상태를 함께 남긴다. 상태는 `unchecked/current/needsReview/checking/sourceMissing` 이다.
단순한 `Piece` 변환은 `unchecked` 이며, 낡음 판정·원본 확인·재확인 동작은 M4/M7/M19 에 남긴다.

목록도 `ListedPiece { piece, status }` 로 같은 상태를 전달한다. 프로젝트는 `ListedProject { project, talks, repositoryUnclear }` 로 대화 수를 함께 준다. 마지막 칸은 어느 저장소의 것인지 모를 때만 있다.
정본 `Piece` 와 `Project` 에는 조회 시점의 값을 저장하지 않는다.
낡음 예시는 `state` 조각으로만 둔다. `decision` 은 낡음 판정 대상이 아니다 (D1 §8).
