# Akra Desktop Agent Guide

Electron client for `akra-gateway` (plan: [`docs/plan/17-akra-desktop`](../docs/plan/17-akra-desktop/README.md)).
The repository-wide rules in [`../AGENTS.md`](../AGENTS.md) still apply.

## Rules

- The renderer never uses Node APIs. Windows use `sandbox`, `contextIsolation`, and no `nodeIntegration`.
- main and renderer talk only through the `window.akra` message bus (`src/shared/bridge.ts`).
- main does not interpret JSON-RPC. It relays strings between a window and that window's Gateway connection.
  Conversation logic lives in the renderer.
- Do not edit `src/shared/protocol/generated/` or `src/shared/protocol/version.ts` by hand. Regenerate with
  `npm run generate:protocol` after a codex upgrade.
- Kernel wire types in `src/shared/kernel-protocol/generated/` come from
  `schema/akra-kernel-spec.json`. Regenerate with `npm run generate:kernel-protocol`; do not edit them by hand.
- Follow the Codex usage policy (plan D-13): development and tests send no model-calling requests
  (`turn/start`, `turn/steer`, …). Use the fake Gateway in `test/fake-gateway/` with recordings.
  Committed fixtures contain only altered content; never commit real recordings.

- Name a button by what it does: "새로 고침" reads the latest state again, "다시 시도" repeats a read or an action that
  failed, and "다시 확인" checks an unknown result or a condition the user just fixed without sending the request again.
  While they run, show "읽는 중…" for the first and "확인 중…" for the last. Messages name the button with the same words.

- Screen text in a moved folder comes from `t("<folder>.<meaning>")` (`T` when the sentence holds an element). Add the key
  to both `src/shared/i18n/ko/` and `en/`; `test/translations.test.ts` lists the moved folders. A key names the meaning:
  when the meaning changes, change the key. Pass `locale()` to `toLocaleString` and `Intl`. Prompts and formats that code
  reads again stay as they are, with the comment `번역 안 함: <reason>`. A draft for the composer is screen text; when
  code looks for one of its lines, the writer and the reader use the same key. English button words: "새로 고침" Refresh,
  "다시 시도" Retry, "다시 확인" Check again ([plan 60](../docs/plan/60-localization.md)).

- `src/renderer/blueprint/` is the target UX with mock data. It imports nothing from `session/`, `rpc/`, or
  `window.akra`. The real app follows its look (plan R10). Both read `src/renderer/design/`: `tokens.css` holds
  colors and sizes, `app.css` the shell and shared parts, `icons.tsx` and `Picker.tsx` the shared components.
  `src/renderer/styles.css` holds only the parts that the blueprint does not have. Do not add a button that
  does nothing to the real app.

## Commands

```bash
npm ci                 # ELECTRON_SKIP_BINARY_DOWNLOAD=1 when the Electron binary is not needed
npm run check          # strict TypeScript for main/preload/tests and renderer
npm test               # vitest, including the fake Gateway over a unix socket or named pipe; the real-git files run
                       # last with 2 workers (project `real-git`, docs/validation/desktop-git-fixture-timeouts.md)
npm run build          # electron-vite bundle into out/
npm run dev            # fetch a missing Electron binary, cargo build akra-gateway, then open the app
                       # (starts the newer of ../target/{release,debug}/akra-gateway if none is running)
                       # cargo comes from PATH or the rustup folders; an idle older Gateway stops first. Without cargo it
                       # stops when the built Gateway is older than the Rust sources
npm run blueprint      # open the UX blueprint screen (src/renderer/blueprint): mock data only, no gateway, no codex
npm run e2e            # build, then drive the app against the fake gateway (CI runs it under xvfb-run)
                       # runs every test/e2e/*.mjs except the manual ones in scripts/e2e-specs.mjs
```

`AKRA_GATEWAY_ENDPOINT` points the app at another gateway endpoint (the fake gateway in tests); `npm run dev` then skips the cargo build.
`AKRA_GATEWAY_BIN` starts that gateway executable instead of a `../target` build; `npm run dev` then skips the cargo build.
`AKRA_DESKTOP_LANGUAGE=en` shows the moved folders in English. Without it the app is Korean (plan 60 §4.2). A scenario page
takes `&language=en`.
`AKRA_DESKTOP_HIDDEN=1` keeps windows hidden so screen tests do not cover the user's other apps. It needs
`AKRA_DESKTOP_USER_DATA` with a temporary folder; without it the app exits, so a test cannot open the data folder of the user.
`AKRA_DESKTOP_USER_DATA=<dir>` moves Electron userData (browser profiles, cookies, settings) to a test folder.
One app runs per userData folder: set it to run `npm run dev` beside an open Akra ADE.
The terminal e2e and the real pty test skip on Windows (a real shell may open a window); set `AKRA_E2E_TERMINAL=1` to run them.
