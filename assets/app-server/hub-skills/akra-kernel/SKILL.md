---
name: akra-kernel
description: Inspect and control the repository kernel through the Akra JSON CLI.
---

# Akra kernel

Generated from schema/akra-kernel-spec.json. Do not edit by hand.

Run `akra describe --json` to inspect input schemas, reasons, and next actions.
Run commands from the target repository.
Use `akra context list --task-id <id> --path <repo-relative-path> --json` (omit unused filters), `show --kind <kind> --key <key>` with the same filters, or `changes` to choose document metadata before using an approved provider read only for a selected:true URI.
Each invocation prints one JSON line. Exit codes: 0 accepted, 2 rejected, 1 invalid input, unavailable, or failed.
A stored command (`state: store` in `describe`) answers after it ran: `result` (done), `rejection`, or `failure` (the cause).
When submitting from a delegation callback, pass the received job ID and token in the parent_callback object. The kernel derives depth from the authenticated parent; direct submissions start at 0, and child submissions are limited to depth 1. Never copy a token into an instruction, result, or diagnostic. A depth_exceeded response means no job was created.
Pass an object field as JSON text, for example `--task '{"title":"..."}'`.
Use `--idempotency-key` for mutations that may be retried across separate invocations.
An omitted key is generated for this invocation only. Preserve an explicit key when retrying.
When a command ends with an error, the output carries `idempotency_key` and, for a kernel error, `error.code`.
Send the same command again with that key: the kernel does not run it twice. Find the code in `errors` of `describe`.
Destructive commands require `--confirm true`.
A missing Gateway permits store commands only. Runtime commands require a running Gateway.
Use `akra web describe` for the owner-only web conversation and user-runtime commands.
A new web turn needs requestId, prompt and target with mode=new, workspace and taskId. An existing turn target uses mode=existing and threadId.
Keep requestId on a retry of the same input. Watch the threadId and turnId returned by submit to read progress and the final state.
If a tool host is selected, set approvalHandoff to chatgpt_poc. Requesting approval opens a confirmation for the person using Web Host.
A command from this CLI starts the kernel only for that command. The session list is not kept between invocations.
`submit_prompt` reads the session list itself when the kernel does not know the thread.
Follow structured `next` actions after rejection. Admission does not mean completion.
Use `akra kernel operation <op_id> --wait --json` to observe completion.
Use `akra kernel history --after <sequence> --wait --json` to wait for records.

## Commands

| Invocation | Effect | Summary |
| --- | --- | --- |
| `akra kernel session load_sessions --json` | read | Load the session list of the workspace. The result arrives as the `sessions` event. |
| `akra kernel session rename_session --json` | write | Rename a session (thread). |
| `akra kernel thread submit_prompt --json` | write | Send a prompt to a thread. The kernel prepares it with planning context and submits a turn. Progress arrives as `prompt_submission` events. |
| `akra kernel thread steer_turn --json` | write | Add a prompt to the turn that is running on a thread. |
| `akra kernel thread stop_all --json` | write | Request a stop of every running turn. |
| `akra kernel parallel enable_parallel --json` | write | Request parallel execution for the attached repository. Acceptance does not mean readiness succeeded; read the parallel query and events. Existing readiness, work permits, and delivery approvals still apply. |
| `akra kernel parallel disable_parallel --json` | write | Request the existing parallel stop policy for the attached repository. Read the parallel query and events for the applied state. This does not revoke issue approvals or replace stop_all for running conversation turns. |
| `akra kernel approval decide_approval --json` | write | Accept or decline a pending approval request. |
| `akra kernel auto_follow set_auto_follow_max_turns --json` | write | Set how many automatic follow-up turns may run after a manual turn. |
| `akra kernel auto_follow pause_auto_follow --json` | write | Pause automatic follow-up turns. |
| `akra kernel planning reset_planning --json` | destructive | Delete planning data (the queue, the directions, or all of it). |
| `akra kernel planning refresh_planning --json` | read | Read the planning queue again. The result arrives as the `planning` event. |
| `akra kernel planning request_task_verification --json` | write | Reserve asynchronous host execution of the fixed recipe explicitly agreed in this criterion. The response confirms only the reservation; read task_evidence and task_verification_finished for the host result. Requires a running kernel. Worker-supplied recipes, commands, statuses and execution facts are not accepted. This does not grant delivery or integration authority. |
| `akra kernel planning prepare_evidence --json` | write | Reserve one evidence attempt for the current task, acceptance scope and running lease. The host chooses the artifact path and observes the source tree. Reuse request_id to recover the same reservation; client-supplied paths, hashes and actor claims are not accepted. |
| `akra kernel planning record_evidence --json` | write | Record pass, fail or blocked for one reserved evidence attempt after the host verifies the fixed artifact and unchanged source. The immutable receipt does not grant delivery or integration authority; read planning for current evidence status. |
| `akra kernel planning waive_criterion --json` | write | Exempt one criterion in the exact current acceptance scope after a verified Desktop human confirmation. Code changes alone do not revoke this exemption; an acceptance scope change does. This does not approve Spec, Delivery or Integrate. Reuse request_id to recover the same receipt. |
| `akra kernel planning create_task --json` | write | Add a planning task as the operator, optionally with acceptance criteria. Missing or null acceptance starts empty; acceptance_revision is host-owned and is not an input. The answer carries the new task id and the new planning revision. |
| `akra kernel planning hand_over_work --json` | write | Hand one chunk of Akra work to the parallel mode of this repository. One `attempt_id` is one run: sending it again keeps the first task and never starts a second one, also after a restart. The worker starts on a new branch, from `start_commit_sha` when it is given, and the kernel opens a new pull request to `base_branch` but does not merge it. `base_branch` must be the integration branch of the repository. Read `handed_work` for the result. The work waits while parallel mode is off. |
| `akra kernel planning update_task --json` | write | Change a planning task as the operator. The title, the priority reason, and the references are replaced; a missing direction, description, status, or priority keeps its value. Missing or null acceptance keeps the agreed criteria; an empty array clears them. acceptance_revision is host-owned and is not an input. `expected_planning_revision` is the revision that the sender read; a different current revision rejects the command. |
| `akra kernel planning delete_task --json` | destructive | Delete a planning task and the references to it. `expected_planning_revision` is the revision that the sender read; a different current revision rejects the command. |
| `akra kernel planning create_direction --json` | write | Add a planning direction as the operator. The answer carries the new direction id and the new planning revision. |
| `akra kernel planning update_direction --json` | write | Replace a planning direction as the operator. A missing summary becomes the title and a missing state becomes `active`. `expected_planning_revision` is the revision that the sender read; a different current revision rejects the command. |
| `akra kernel planning delete_direction --json` | destructive | Delete a planning direction, its tasks, and the references to them. The default direction is kept. `expected_planning_revision` is the revision that the sender read; a different current revision rejects the command. |
| `akra kernel planning export_planning_files --json` | write | Write the stored planning support files into the primary checkout of the repository as files to edit. Planning data does not change. The answer carries the directory and the paths. Not available on Windows. |
| `akra kernel planning apply_planning_files --json` | write | Read the exported planning support files and store them. The export recorded the planning revision; a different current revision rejects the command. Not available on Windows. |
| `akra kernel planning promote_draft --json` | write | Promote a saved planning editor draft into active planning as the operator. `expected_planning_revision` is the revision that the draft was made from; a different current revision rejects the command. A draft that fails validation changes nothing; the answer carries the validation result. |
| `akra kernel parallel save_parallel_agent_profiles --json` | write | Replace the parallel agent profiles of the repository in its primary checkout. The profiles are validated first; an empty list restores the built-in profiles. Not available on Windows. |
| `akra kernel issue set_issue_automation_mode --json` | write | Persist the issue collection mode: off or observe. Raising the mode requires Desktop human confirmation; lowering it does not. The answer follows the ledger commit. |
| `akra kernel issue set_issue_autonomy --json` | write | Persist the runtime issue autonomy level: off, observe, or propose within the file policy cap. Raising the level requires a current Desktop human confirmation. Reuse command_id and the idempotency key to recover the same result. |
| `akra kernel issue apply_issue_comment_request --json` | write | Apply a recorded issue comment request with native confirmation. |
| `akra kernel issue set_issue_binding_paused --json` | write | Request a durable pause or resume for one issue binding. The response confirms acceptance; only a completed receipt confirms that in-flight effects have drained. Resuming requires an exact current Desktop human confirmation. Requires a running kernel; other bindings and ordinary tasks continue. |
| `akra kernel issue retry_issue_account_quota --json` | write | Queue one fresh account quota read for a current automatic issue hold. This does not approve work or replay an attempt. |
| `akra kernel issue answer_issue_decision --json` | write | Record an answer to one open issue decision. Only a verified Desktop confirmation produces a human answer; human gates reject unverified answers. The current basis is checked atomically; an outdated request closes as superseded without applying its answer. Reuse the idempotency key to recover the same receipt. |
| `akra kernel issue ask_issue_decision --json` | write | Open one choice question from the running issue worker to a person. The server finds the issue and the thread from the running lease of `branch` (the asking worktree's current Git branch); the question text and labels pass the shared-copy policy. The task then waits as awaiting_user: end the turn after the command answers. A person's answer arrives once in the same thread. Resending the same question returns the same decision; another question beyond the open limit is rejected. |
| `akra kernel issue hold_issue --json` | write | Hold one issue work order and revoke its unused work permits. Running turns are preserved. Reuse command_id to recover the same intervention receipt. |
| `akra kernel issue release_issue --json` | write | Release one issue hold. Previously revoked permits stay revoked until fresh approval and gate checks. Reuse command_id to recover the same intervention receipt. |
| `akra kernel issue steer_issue --json` | write | Queue guidance before execution, or steer the linked running thread once. An unknown delivery is not retried automatically. Reuse command_id to recover the same intervention receipt. |
| `akra kernel issue take_over_issue --json` | write | Take over one issue work order. Automatic continuation, delivery, and cleanup are disabled while its branch, worktree, and thread are preserved. |
| `akra kernel issue retriage_issue --json` | write | Invalidate one issue assessment and revoke its existing work permits so that the current issue can be assessed again. |
| `akra kernel issue cancel_issue_work --json` | destructive | Cancel one issue work order and its task lineage. Requires confirm: true and revokes all unused work permits. |
| `akra kernel issue track_issue --json` | write | Track a stable issue reference in the attached workspace. Tracking does not grant work permits. |
| `akra kernel issue untrack_issue --json` | write | Untrack one issue and stop its automatic work. Existing branches, worktrees, and threads are preserved. |
| `akra kernel issue sync_issues --json` | read | Request an immediate issue collection cycle. Concurrent requests coalesce. The command accepts scheduling; the issues event reports a later ledger revision. Off mode rejects the request. |
| `akra kernel delegation submit_delegation --json` | write | Accept one text-only delegation job using a durable request key. `backend: dot_room` sends it to the user's dot; dot jobs run one at a time, later jobs wait in line, and a sent dot job cannot be stopped. |
| `akra kernel delegation cancel_delegation --json` | write | Cancel one delegation job by ID. With `only_if_not_sent: true`, cancel only a job that was not sent yet. |
| `akra kernel delegation checkpoint_delegation --json` | write | Record progress through the trusted delegation callback channel. |
| `akra kernel delegation report_delegation_result --json` | write | Finish a delegation through the trusted delegation callback channel. |
| `akra kernel delegation retry_delegation --json` | write | Create a new job for a safely retryable delegation. Reuse the request idempotency key for the same retry. |
| `akra kernel pull_request decide_pr_creation_offer --json` | write | Decide one pending PR creation offer at its revision: register or ignore_once. Register reads the worktree and GitHub again; changed evidence closes the offer as evidence_changed. Registration records the PR once and starts one defensive PR review unless review is off; it does not queue PR validation. A decided, expired or changed offer rejects as decision_superseded. Requires a running kernel. |

Pass input fields as `--field value`. Use the input schema from `describe` for required fields and types.

## Ask a person during issue work

A worker on an issue work order asks a choice question with `ask_issue_decision`. Do not pass an issue number:
the kernel finds the issue and this thread from the running lease of `--branch`.

```sh
akra kernel issue ask_issue_decision --workspace <repository checkout> --branch "$(git branch --show-current)" \
  --question 'Keep format A or move to B?' \
  --options '[{"id":"a","label":"Keep A"},{"id":"b","label":"Move to B"}]' --recommended a --json
```

- Use 2 to 32 options; the option id `reply` is reserved. The question and labels become a shared copy for a person: never put secrets in them.
- `--workspace` is the repository checkout (the first line of `git worktree list`). A slot worktree cannot attach the kernel.
- After the command answers, end the turn. The task waits as `awaiting_user`; the answer arrives once in this thread.
- Sending the same question again returns the same decision. `issue_question_limit` means a question is already open: do not ask again.
- The asking connection cannot answer its own question (`own_issue_question`). A person answers it in Desktop.

## Send work to the user's dot

Send a text job to the user's dot with `submit_delegation` and `--backend dot_room`. Inside an Akra Codex turn the CLI binds the job
to this conversation through `CODEX_THREAD_ID`; the person sees it there as sent by Codex.

```sh
akra kernel query dot_backend --json
akra kernel delegation submit_delegation --backend dot_room --instruction 'Survey ...' \
  --dot-settings '{"effort":"high"}' --json
```

- Only the instruction text goes to the dot, as a new job without this conversation. Put the needed context in the text.
- `dot_settings` asks for a subagent model and effort. Use only values in `dot_room.choices` of `dot_backend`; omit a field for the default.
- The dot runs one job at a time. A later job waits in line. A sent job cannot be stopped; `cancel_delegation --only-if-not-sent true` cancels a job that was not sent.
- After the job is accepted, report it and end the turn. Do not wait for the result in the same turn: a dot job takes minutes.
  The result arrives in the conversation's dot jobs, and the person passes it on. `akra kernel query delegation_result --id <id> --json` reads it.
- A sandbox that blocks the Gateway socket makes the command fail as unavailable. Report that; do not retry in a loop.

## Point at a place in Akra Desktop

In an answer shown in Akra Desktop, a Markdown link to an `akra:` reference becomes a button. The person presses it to open the place; nothing opens by itself.

- `akra:panel/<id>`: a side panel, for example `review`, `graph`, `kernel`, `issues`, `browser`, `work`, or `docs`.
- `akra:review?path=<repository-relative path>&line=<n>`: a changed file in the review panel. `line` is optional; the file opens, not the line. URL-encode the path.
- `akra:commit/<sha>`: a commit in the graph panel. Prefer the full lowercase sha; a short sha (7+ characters) opens only a commit the graph has already loaded.
- `akra:task/<id>`: an active planning task in the Akra panel.
- `akra:thread/<id>`: another conversation.

Example: `[the failing check](akra:review?path=src/lib.rs&line=42)`. An unknown or malformed reference stays plain text.

## Queries

- `akra kernel query delegations --json`: List the 100 newest delegation jobs, optionally of one Codex thread, of one backend kind, or created before a time.
- `akra kernel query delegation --json`: Read one text-only delegation by ID.
- `akra kernel query delegation_result --json`: Read the stored text result for a delegation.
- `akra kernel query delegation_backends --json`: Check the live Desktop chat backend.
- `akra kernel query dot_backend --json`: Check only the dot message room backend of the attached repository. It does not start Codex.
- `akra kernel query delegation_my_turn --json`: List delegations that require human attention.
- `akra kernel query feature_bindings --json`: Read the attached repository's stored PR review mode.
- `akra kernel query pr_review_result --json`: Read the latest stored review for a pull request in the attached repository.
- `akra kernel query sessions --json`: The session list of the workspace and its load state.
- `akra kernel query auto_follow --json`: The automatic follow-up settings. They are the same for every thread.
- `akra kernel query thread_activity --json`: The threads that still have work: a running turn, a pending approval, or automatic follow-up.
- `akra kernel query planning --json`: The planning queue and the first bounded page of current task evidence when available. Follow task_evidence.next_task_id with the task_evidence query to read later tasks.
- `akra kernel query list_tasks --json`: Read all persisted tasks, including completed and cancelled tasks, with their editable fields and the planning revision from the same authority snapshot. This reuses the planning-tool list_tasks read and never starts work.
- `akra kernel query task_result --json`: Read one exact persisted task ID with stored execution, delivery, host evidence and immutable work-order/PR lineage. Completed and cancelled tasks remain queryable after delivery-queue pruning. Missing or unavailable lineage is explicit; the query never starts work or infers external issue closure.
- `akra kernel query handed_work --json`: What became of one attempt that hand_over_work sent: not_known, waiting, running, pull with the number and the head commit, or failed with a reason. It is read from stored records, so a restart does not change it. A missing work means that the records cannot be read; it does not mean not_known.
- `akra kernel query task_usage --json`: Read one task's observed token lower bound, exact operation/thread links and unobserved executions. Repeated cumulative snapshots are deduplicated. Missing usage is null; old unlinked delegations are repository-scoped gaps, not zero-cost task executions. This is not billing or a complete cost estimate.
- `akra kernel query task_evidence --json`: Read current task acceptance scopes and host-observed evidence without creating attempts or artifacts. Choose explicit task_ids or after_task_id, never both. The default and maximum limit are 256; truncated and next_task_id describe later tasks. Unavailable source observations do not become Pass or Pending.
- `akra kernel query parallel --json`: The parallel mode state: pool, agents, merge queue, and pull request validation.
- `akra kernel query attention --json`: Current unresolved demands from kernel activity, planning, PR validation, open decisions, terminal kernel turns and typed delivery evidence waits. Each item identifies a subject and source revision and gives a summary and next steps. Only a change to the underlying authority resolves a demand; reading, pinning or snoozing it does not change this list. Personal display preferences are not kernel execution controls.
- `akra kernel query history --json`: A page of the decision log after a cursor. Send the answer's `next_after` as the next `after`. `recorder.degraded` means the kernel lost records and recovery is incomplete.
- `akra kernel query operation --json`: The state of one operation and its records. `op_id` comes from the `operation` of a command answer.
- `akra kernel query issue_automation --json`: The stored off/observe mode, binding, catalog revision and polling status. An unavailable store is explicit; an empty list is not substituted.
- `akra kernel query issue_automation_policy --json`: The effective issue automation policy, authoritative merge provenance and known policy files in the representative workspace. Invalid policy is explicit and no file, work or execution grant is created.
- `akra kernel query issues --json`: A page of the local issue ledger. The default limit is 50 and the maximum is 100. Return the opaque next_after as after; it is bound to the workspace and is separate from source-discovery cursors. Only a current shared observation contains disclosed title/body. Triage and groups are server projections; report counts cover the complete query scope, not just this page.
- `akra kernel query issue --json`: One local issue selected by its full stable reference in the attached representative workspace. Ready, not_found and unavailable are distinct. The result contains only current disclosed content, stored assessment and global observation report; it never creates work.
