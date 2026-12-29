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
writer cannot be distinguished. Missing evidence keeps retries locked.

The room button checks both IDs with the local Gateway and opens the existing
DotDock. It does not need remote sidebar discovery or a new delegation.
`test/e2e/akra-gateway.mjs` runs the production window against a temporary
WebSocket Gateway, including close, reopen, notification and reconnection.

## Source contract for C7

- `getSnapshot` returns a stable immutable **complete** UI snapshot. Merge A1
  `read(after)` deltas by `Said.number` in the source, not in the renderer.
- `subscribe` announces snapshot changes. No timer is required by the UI.
- `say` and `answer` resolve only after acknowledgement. A known pre-dispatch
  rejection can throw `AkraWriteNotSent`; any other rejection is treated as an
  unknown outcome and locks retries across screen navigation.
- Reconcile unknown writes before installing a replacement source, also after
  reconnect/restart. B7 has no manual force-resend or unverified unlock. Durable
  write identity and recovery belong to C7/the host, not this transient UI.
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
