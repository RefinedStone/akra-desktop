# Desktop interaction acceptance: plan 36, plan 37, and Diff

2026-12-08. Review base: `dev@37f5b341a6d41cd95299874e30b82a57ae5ab68a`.
This is a bounded regression/acceptance increment, not a declaration that the
three epics or the separate future installation/panel-storage features are done.

## Model-free regression

| Scope | Previous evidence | This increment |
| --- | --- | --- |
| #3219 / #3201 | #3244 shim approval cases; [G2 real-turn receipt](plan37-g2-real-turns.md) | `remote-host-write.mjs`: allow once, deny from a second window, provider-side resolution in both windows without a reply, retired-card silence and disabled PoC host refusal. Check raw fake Gateway replies, not just the first answer accepted by the fixture. The fake Gateway is not the real driver. |
| #3166 / #3163 | #3179, #3252, #3260, closed #3171 and #3172 | Main accepts at most one pending `ui_wait` per conversation turn. A parallel call is denied before renderer dispatch; elapsed time is monotonic, the remaining budget clamps the next call, a failed relay releases the slot, and an old turn cannot spend the new turn's budget. The 10s request limit and 5-minute aggregate policy remain. IPC scheduling/relay completion can add overhead; this does not measure Codex's actual MCP timeout. |
| #2827 / #2949 / #2947 | #3158, #3160, #3267; [diff navigation](diff-navigation-context.md) | `diff-feedback-input.mjs` adds Chromium composition via CDP in a temporary, hidden Electron test window with a fake Gateway. Both Enter and Escape arrive as trusted composing keydowns, the editor and draft remain, no turn starts, and the composed Korean text is committed once. The CDP composition-end event need not be trusted (observed false on this build). The existing synthetic composition, keyboard navigation, mode/zoom and in-flight draft assertions remain. This is not a physical OS IME or DPI test. |

### Execution and limits

The initial Windows Electron run against the review base did not reach its first
window assertion and was stopped. Open PR #3285 records the same first-window
startup obstruction (Gateway profile initialization). Do not duplicate that
change here. For focused screen verification only, temporarily applied its
exact head `5845e43eafdd548000a5bec4c1aca507ff680256` (three files), rebuilt,
ran `remote-host-write.mjs` and `diff-feedback-input.mjs` separately and
observed exit 0 for each. The initial CDP diagnostic expected a trusted
compositionend and failed; inspection showed trusted composing keydowns but an
untrusted CDP compositionend, so the assertion now distinguishes these events.
The successful input run is not evidence of a physical keyboard test.
The #3285 overlay was removed from the worktree; this PR does not include it.
These screen results apply to the combined source, not the standalone branch
with the startup defect. Re-run on the integrated source after #3285 is resolved.

Reproduce with the built Desktop and only fixture endpoints:

```sh
cd desktop
npm ci
npx vitest run test/browserAgentService.test.ts
npm run check
npm run build
node test/e2e/remote-host-write.mjs
node test/e2e/diff-feedback-input.mjs
node test/e2e/diff-navigation.mjs
```

Keep the full planner and E2E status separate from focused runs. None of the
above tests sends a real ChatGPT/Codex model turn or changes a real account,
OS display configuration or OS input method.

## Remaining acceptance (do not replace with fixture success)

| Owner / issue | Required observation |
| --- | --- |
| #3219 / #3201 | With explicit user authorization for the real account/tool turns, use a harmless read-only test tool and a disposable conversation. The user chooses Allow once on one card and Deny on another. Record two distinct turns/cards, one matching driver decision each, no duplicate response, no session-wide approval, and visible final state. Do not automate the user's approval, change connector approval settings, or capture tokens, raw personal content, or private audit data. Record the operator's G2 account-warning check. The Gate 1 account Usage observation is recorded in [plan 37](../plan/37-chatgpt-thread-mirror-poc.md#11-게이트와-중단-기준). |
| #3166 / #3163 | With permission for the actual Codex model turn, record the installed Codex version, effective MCP config, and the actual bounded `ui_wait` tool invocation/response, including elapsed time, with no events after the current cursor. Record any early completion/timeout/unsupported case accurately; a configured timeout value, fake Gateway, or broker-only frame is not proof of actual Codex timeout behavior. Check that no screen event starts a turn and keep #3166 open until this is observed. Observed 2026-12-08: [plan 36 real turns](plan36-real-turns.md). |
| #2827 / #2949 / #2947 | On an actual Windows 4K display at OS scaling 100% and 150%, verify the right review panel, tabs, composer, and narrow layout without overlap, and compare the same selected row at split/unified and scoped zoom. On an actual Windows/macOS Korean input method, compose a Korean note, press Enter/Escape during composition and verify no add, close or turn submission; commit text, add explicitly and verify exact payload against the fixture. Record actual OS, display resolution and scaling, input method, source SHA, pass/fail and any unexecuted rows. Use [the existing OS checklist](desktop-manual-os-checklist.md); do not change the operator's global settings automatically. |

#3174 remains decision-gated. #3196 is separate future tunnel installation and
lifecycle ownership, not a prerequisite for the existing ChatGPT thread-mirror
acceptance. Preserve these issues and the epic closure conditions.
