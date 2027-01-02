# Akra conversation and sheet (B7)

This is the product renderer for plan 65's selected C layout. It uses A1's
`ReadResult`, `SheetBody`, `SayParams` and `AnswerParams`. It does not choose
engines, interpret receipts, create dot rooms, poll a Gateway, or start work.

The local main window installs the source after initialization and a successful
`akra/work/read`. An unsupported Gateway has no sidebar entry. Notifications
drive subsequent reads. Reconnect starts at zero. Before dispatch we save a
cursor and a digest of the expected user line, never the text. A matching new
line can settle a lost acknowledgement. For an answer the original question
must also be gone. A1 has no client write ID, so identical lines from another
writer cannot be distinguished. After a complete read with no matching line,
only the Resend button can replace the outstanding write. A late original
write can still produce a duplicate. The session keeps the original message
and workspace in memory. After an app restart, enter the message again.

The line under the input says whether this Gateway replies (`answering`),
listens now or could not reply (`listening`). Only a failure offers Retry. It
calls `akra/work/listen`, which hears the saved words again and writes nothing.

The room button checks both IDs with the local Gateway and opens the existing
DotDock. It does not need remote sidebar discovery or a new delegation.
`test/e2e/akra-gateway.mjs` runs the production window against a temporary
WebSocket Gateway, including close, reopen, notification and reconnection.

## Project context (V2)

`source.context` reads `akra/project/*` of the same Gateway. It is read when
the screen opens, when a line with context arrives, when the window gets the
focus, and after `akra/project/changed`.
While it is off or unsupported its snapshot is null, and the screen is the one
without context. Only an edit that could not be saved because of that is shown.

- An answer shows the original text from its `readPieces`. On a lock change
  the renderer drops the sourced answer immediately. The Gateway checks
  access again before returning the text and its citations. While the list
  is stale, the conversation, context panel and structure view hide quoted
  text, project names and edits. A fresh list must confirm access to show them.
- The list follows the project of the latest line with context. It stays on the
  project of an open edit. Edits survive navigation and reconnection to the same
  Gateway and account (`editOwner`). An edit of a locked project is kept but not
  shown or saved.
- A source `codex:<thread>:["turn","item"]` opens the conversation at that turn.
  A `said` source moves to that line. Other sources show only what they are.
- A picked project is sent with `projectId` and the number of its question
  (`questionNumber`), and never clears the input. `canPick` closes a question
  after its pick or after a newer question in the same folder that offers one of
  its projects. An older pick has no number: it answers each question before it
  that offers its project.
- A source can come after its answer. That line of Akra has the number of the
  answer in `questionNumber`. It stays under that answer and never changes the
  selected work.
- A locked project is never named and its context text is not shown.
- A work belongs to the only project that has its folder as a place. Its
  repository id and name come from GitHub and never match the list. While the
  context is on, a work without such a project (also a linked worktree) shows
  "프로젝트 이름 미확인": its project can be locked. Only a folder in `newFolders`
  keeps its name: the Gateway checked that its repository is neither listed nor
  forgotten, so it has no past conversation and was never locked. The list is
  read again when a work comes from another folder.
- `pastProjects` names, for each sheet part, chunk and decision, the projects
  that its writer saw in the context, used or not. A project that came with a
  piece is the last eight characters of its id. The text is shown only while
  each of them is known to be unlocked (`hidesText`). It is hidden as a whole
  when one was locked or forgotten later, while there is no context list, and
  after a failed read of the list (`stale`): a bot can write an answer in other
  words, so the text is never compared. What the person answered stays visible.
- Bots and engines appear only in the structure view.

`test/e2e/akra-context.mjs` checks this in the production window against the
fake Gateway. `test/e2e/akra-context-gateway.mjs` uses a real Gateway, a real
ledger, synthetic Codex conversations and a fake bot. Run it by hand: it needs
`AKRA_GATEWAY_BIN` and `AKRA_CODEX_ENTRY`, and on Linux an `XDG_RUNTIME_DIR` that
only you can write: the Gateway trusts no program below `/tmp`. It also runs on Windows, and on a
busy computer: an answer reads the ledger and does not wait for the list of
conversations (#4627). The test keeps the app's
`akra/kernel/extensions/attach` away from the Gateway: the Gateway would open the
user's own extension data and not the test's folder (#4629).

## Source contract for C7

- `getSnapshot` returns a stable immutable **complete** UI snapshot. Merge A1
  `read(after)` deltas by `Said.number` in the source, not in the renderer.
- `subscribe` announces snapshot changes. No timer is required by the UI.
- `say` and `answer` resolve only after acknowledgement. A known pre-dispatch
  rejection can throw `AkraWriteNotSent`; any other rejection is treated as an
  unknown outcome and locks retries across screen navigation.
- Reconcile unknown writes before installing a replacement source, also after
  reconnect/restart. A resend must still match the outstanding row ID under the
  journal lock. An answer also requires the original question to remain open.
- A question's identity is `workId + questionId`, independent of wording/labels.
  A new question needs a new ID; UI text changes never release a write lock.
- `openRoom` opens exactly the supplied existing `dotId + roomId`. It must not
  create a room, throw work again, or copy dot messages into this conversation.

Human folds and unsent text survive screen navigation in the installed source.
The last numbered conversation line selects its work; a line without a work
does not resurrect an old sheet. A work with no parts still shows its stage and
existing room link; its questions stay in the conversation. Input edit revisions
keep a newly retyped draft after an older send completes. Each installation has
a new generation, even for the same source object, so stale cleanup and write
completions cannot mutate a replacement binding. Reinstallation is not a recovery
mechanism: C7 must still reconcile outstanding writes first.

## Isolated verification

`desktop/scenarios/65-akra-sheet` installs a fake source backed by the same
`tests/fixtures/akra_work_contract_v1.json` as Rust. Its imports and globals exist
only in the scenario build, never the product build.

- `npm run check`
- `npx vitest run src/renderer/akra/akraSurface.test.ts test/akraWorkContract.test.ts test/translations.test.ts`
- `npm run scenario:capture -- 65-akra-sheet`
- `test/e2e/akra-sheet.mjs` (discovered by `npm run e2e`; select only its shard
  for this slice). It runs the real App/Sidebar/product renderer in a hidden,
  no-preload Electron window with fake Gateway/bridge responses and a temporary
  profile. It asserts no external requests, no IPC, and no visible-window event.

Keyboard tests synthesize DOM composing-Enter; they are not a live OS-IME test.
No actual Gateway, dot account, GitHub write for delegated work, or model is
exercised by these screen tests.
