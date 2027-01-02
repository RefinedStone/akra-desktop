# R4: native recovery consent, not enabled (#3733)

This is the native ADE owner's confirmation code, before integration. It does
not register a renderer command, a CLI/MCP method, a Tunnel route, or a consent
issuer. No installed app or real account was used for development or tests.
Ordinary Peek and the existing live managed read retain their current contract.

## What the main-side UI does

- The Windows-local request names one already-admitted execution and the paired
  Tunnel. The dialog displays short verified local labels, purpose, precise
  data classes and the remaining TTL (15 minutes at most, rounded up to display
  minutes). Cancel is the default. The consent excludes output, file paths,
  commands, launches, retry and cancellation.
- Display only: the owner window adapter uses the native message-box API, with
  its original app-owned lifetime as the cancellation signal. It does not read
  an issue confirmation, provider approval, presented token or renderer bool.
- The trusted resolver must sample current identity and admission evidence
  before display, after the native click, and at the one-use local handoff.
  The displayed candidate, original expiry and exact private basis must agree.
  A required, non-reusable authorization epoch comes from the future trusted
  issuer. A revoked authorization must never regain its old epoch, even if the
  exact account, pairing, execution and original display basis are restored.
  This module neither assigns nor mints the epoch. It never displays it.
  Absent evidence, owner changes, revocation, expiry, rollback, replacement
  candidates, and resolver errors fail closed. The returned object is an
  in-process, one-use marker, not a signed grant, serializable token, owner
  identity or production evidence. The Windows TypeScript tests inject synthetic
  private state and a synthetic native answer; they do not open a live modal.
  Each live lookup (including final one-use handoff) waits at most ten seconds
  and never past the applicable expiry. The whole prompt waits at most two
  minutes. Shutdown and timeouts settle the caller even if a dependency
  ignores its cancellation signal. Late returns cannot approve or affect the
  next request. This is a caller wait bound, not a claim that a stuck backend
  has stopped its work. The staged copy describes expiry and invalidation; it
  does not promise a revocation control the product does not yet have.

## What must be connected before enabling any issuance

1. An app-owned Windows window may select an execution, but selection carries
   zero authority. A private resolver must independently join actual current
   verified WebHost/account and main owner lifetime to the original ADE
   execution intent, plus **actual Tunnel admission** from the R3 host journal:
   the exact effect and execution/attempt/generation relation. The original
   ADE `send_started` only records intent before transport; it is not admission.
2. The app must obtain the *actual* paired Windows process and process-birth
   identity through the existing OS-backed private channel, not via a value
   sent by the caller. Same-SID local pipe authentication proves ownership of
   an OS process, not the WebHost account, pair membership, host journal or
   execution relation. The combined basis must be built by the trusted
   issuer and invalidated on real account/host/device/pair/origin changes.
   Today the existing ADE native confirmation path is typed to issue decisions,
   and the Generic ADE and Tunnel endpoints do not carry that combined basis.
   No fallback based on a guessed ID, unauthenticated frame, shell process,
   cached state, issue receipt or broad WebHost approval is acceptable.
3. The owner-visible selection and Rust/host issuer must meet on an existing
   authenticated, purpose-typed private boundary. Commit needs an **atomic
   current-basis recheck** against the same field set, fixed expiry, and the
   active non-reusable authorization epoch, and one issuance per approved
   execution. The Electron marker must never
   become wire authority. The issuer must not retain raw proof or payload;
   reads cannot issue, extend, resurrect or modify grants. Revocation and
   expiry must be checked at read and just before sending even after a
   successful metadata projection. The closed-observation read may then use
   the previously admitted execution without inheriting the retired Chat
   binding, and only while the independent explicit grant remains valid.
4. Before release: isolated Windows test with the actual owned native window,
   trusted resolver, paired process and matching real host admission; reconnect
   after sealing just the Chat/observation binding. Prove no state/audit
   writes, model calls, process launches, or slot/queue work on reads. Repeat
   with account, origin, process, host, generation, expiry and revocation
   changes between preparation, native click, read and final transmission.

Tests in the paired-transport fixture separately demonstrate native Windows
owner-only pipe reconnection with synthetic admission and consent, not production
issuance. Production support for other OSes, remote issuance, and approval
surviving ADE/Tunnel process restart are not claimed. No PID-only worker liveness
claim follows from the UI or from a recently reported heartbeat.
