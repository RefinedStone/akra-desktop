# 44. 기획에서 화면까지: 화면 시나리오와 mock 하기 쉬운 Desktop 구조

상태: **부분 구현**. S1 – S4 는 구현했다. S5, S6 은 Proposed 이다. · 기준일: 2026-12-16 (Asia/Seoul) ·
기준 커밋: `f8fbfb91c` (`origin/dev`) ·
관련: [plan 18 kernel 구조](18-akra-kernel-architecture.md), [plan 33 사용자 흐름](33-akra-desktop-user-flows.md),
[plan 35 화면 증거 고리](35-akra-desktop-visual-evidence-loop.md),
[R10 블루프린트](17-akra-desktop/roadmap/R10-blueprint-port.md), [plan 43 dot 위임](43-dot-delegation-backend.md),
[결정 D-13](17-akra-desktop/03-decisions.md)

## 한 줄 요약

기획 문서가 끝나도 사용자가 볼 화면이 없다. 이 계획은 기획마다 "화면 시나리오"를 하나 만들게 한다. 시나리오는 kernel 이
줄 답을 가짜로 적은 파일이다. 이 파일로 **실제 Desktop 화면**을 띄운다. 따로 만든 mock 앱(블루프린트)은 쓰지 않는다.
renderer 가 밖과 통하는 길은 `window.akra` (`AkraBridge`) 하나뿐이다. 그 자리에 시나리오를 읽는 가짜를 끼운다. 그러면
Electron, Gateway, 데몬 없이 브라우저에서 화면이 뜬다. 같은 파일을 가짜 Gateway 도 읽으므로, 구현이 끝나면 시나리오는
화면 시험이 된다.

## 1. 사용자가 원하는 것 (요청 2026-12-16)

- 문제: 기획에서 결론(사용자에게 보이는 UI 수준의 mock)이 나오지 않는다. 예전 시도(블루프린트)는 멈추었다.
- 요청: 이것을 체계로 만든다. mock 개발이 쉬운 프론트엔드 구조도 필요하다.
- 사용자 결정 (2026-12-16):
  - 블루프린트는 나중에 지운다 (§5.7, S5).
  - 기획 문서를 먼저 쓴다. 구현은 이 계획이 받아들여진 뒤에 한다.

## 2. 범위

### 2.1 목표

- 기획 하나에 화면 시나리오 하나 이상이 있다. 누구나 명령 하나로 그 화면을 연다.
- mock 은 실제 renderer 의 컴포넌트로 그린다. 구현할 때 화면을 다시 옮겨 그리지 않는다.
- 기획 문서에 "사용자 화면" 절이 있다. 이 절이 빠지면 검사가 실패한다.
- 기획의 첫 구현 조각은 화면 조각이다. 뒷단 조각은 시나리오의 가짜 답을 하나씩 실제 답으로 바꾼다.

### 2.2 하지 않는 것

- TUI 와 Admin 은 다루지 않는다. 대상은 `desktop/` 이다.
- 새 도구(예: Storybook)를 넣지 않는다. 이미 있는 Vite, 가짜 Gateway, `playwright-core` 로 한다.
- 이미 있는 28개 파일의 `window.akra` 직접 호출을 한꺼번에 고치지 않는다 (§5.4 R3).
- 이 계획은 kernel 계약을 바꾸지 않는다. 각 기획의 시나리오가 그 기획이 제안하는 계약을 적는다.
- 시나리오 모드는 모델을 부르지 않고 Gateway 에 접속하지 않는다 (D-13).
- 시나리오에 실제 계정 값, 회사명, 내부 주소를 넣지 않는다. 이 저장소는 공개 저장소이다.

## 3. 지금 있는 것 (`f8fbfb91c` 에서 확인)

| 사실 | 값 | 근거 |
| --- | --- | --- |
| 블루프린트 | 실제 화면과 따로 만든 앱이다. 2,911줄 (시험 포함). 자체 `Sidebar`, `Composer`, `store`, `mockData` 를 가진다 | `desktop/src/renderer/blueprint/` |
| 블루프린트 규칙 | "블루프린트는 계속 mock 으로 둔다 (`session/`, `rpc/`, `window.akra` 를 읽지 않는다)" | [R10 규칙](17-akra-desktop/roadmap/R10-blueprint-port.md#규칙) |
| 갈라짐 | 2026-11-27 – 2026-12-16 사이 커밋: 실제 renderer 200개, 블루프린트 0개 | `git log --since=2026-11-27` |
| 블루프린트를 쓴 기획 | 화면을 넣은 기획은 plan 33 이 마지막이다. plan 34 – 43 중 블루프린트에 화면을 넣은 기획은 없다. plan 35 는 블루프린트를 판정의 기준 화면으로 쓰자고 제안한다 | 각 문서의 "블루프린트" 언급, [plan 35](35-akra-desktop-visual-evidence-loop.md) 의 J-07, V4 |
| 기획 형식 | 화면 절이 정해져 있지 않다. 문서 PR 의 로컬 게이트는 `git diff --check` 이다 | AGENTS.md |
| 조각 순서 | 화면이 뒷단 뒤에 온다. plan 43 은 Desktop 조각 P5 를 맨 끝에 두고 합계에서 뺐다. plan 29 는 화면 조각 D6 이 뒷단 조각 D1 – D5 뒤에 있다 | [plan 43 §7](43-dot-delegation-backend.md#7-조각과-견적), [plan 29](29-akra-delegated-execution.md) |
| renderer 의 바깥 경계 | `window.akra` 하나이다. 형식은 `AkraBridge` 이다 (최상위 멤버 46개, 파일 642줄). Gateway 통신은 `send` 와 `onMessage` 한 쌍이다 | `desktop/src/shared/bridge.ts`, `desktop/src/renderer/env.d.ts` |
| renderer 의 Node 사용 | `process`, `require` 를 쓰지 않는다 | `src/renderer` 검색 |
| 직접 호출 | 28개 파일이 `window.akra` 를 부른다 (멤버 30개). `.tsx` 115개 중 51개가 `session/` 을 직접 가져온다 | `src/renderer` 검색, `blueprint/` 제외 |
| props 로 받는 예 | `DelegationPanel` 은 데이터와 동작을 `DelegationActions` props 로 받는다 | `desktop/src/renderer/work/DelegationPanel.tsx` |
| 가짜 Gateway | 녹화 JSONL 을 method 이름으로 재생한다. 요청 하나 뒤에 알림을 이어서 보낸다. dot 실시간 상태를 흉내 낸다. 녹화는 5개이다 | `desktop/test/fake-gateway/fakeGateway.ts` (`loadReplayTable`, `loadReplaySegments`) |
| 화면 시험 | `test/e2e/*.mjs` 파일 95개 중 85개가 가짜 Gateway 를 쓴다. runner 는 시험마다 임시 `AKRA_DESKTOP_USER_DATA`, `AKRA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` 을 만든다 | `desktop/test/e2e/`, `desktop/scripts/run-e2e.mjs` |
| 블루프린트 진입 | `AKRA_DESKTOP_BLUEPRINT=1` 이면 main 이 `blueprint.html` 을 연다. `ready` 를 보내지 않으므로 Gateway 에 접속하지 않는다 | `desktop/src/main/index.ts` |
| 캡처 방법 | 숨긴 창에서 상태가 바뀔 때만 찍는 방법을 시험했다 (관측점 17개, 22.3초) | [plan 35 §2](35-akra-desktop-visual-evidence-loop.md#2-시험-실행-2026-12-03) |
| main 의 직접 호스트 호출 | main 은 IPC 를 받아 git 을 읽고 (`gitStatus` 등), 터미널과 브라우저를 연다. Gateway 를 거치지 않는다 | `desktop/src/main/index.ts` 의 `ipcMain.handle` |
| 같은 method 의 여러 답 | `loadReplayTable` 은 같은 method 의 첫 답만 남긴다. 위임 화면 시험은 `akra/kernel/query` 하나를 `query.type` 과 `id` 에 따라 다르게 답한다 | `fakeGateway.ts`, `desktop/test/e2e/delegation.mjs` |
| 앱 시작이 부르는 bridge | `settings.onOpen` (해제 함수를 돌려받는다), `settings.reportWorking`, `vaultRestore.projectChanged`, 세션의 `onMessage`, `onConnectionState`, `ready`. 진입점은 `StrictMode` 라서 개발 중에 두 번 마운트된다 | `App.tsx`, `session/desktopSession.ts`, `main.tsx` |
| 타입 검사 범위 | `tsconfig.web.json` 은 `src/renderer` 와 `src/shared` 만 본다. `tsconfig.node.json` 은 main 쪽만 본다 | `desktop/tsconfig.*.json` |

## 4. 원인

1. **mock 이 복사본이다.** 블루프린트는 실제 화면과 코드를 나누지 않는다. 새 기획의 화면을 그리려면 먼저 복사본에 지금의
   화면을 다시 만들어야 한다. 이 비용은 실제 화면이 바뀔 때마다 커진다. mock 을 끝내도 실제 앱에 한 번 더 옮겨야 한다
   (R10 의 "옮기지 않는 것" 표).
2. **기획 형식에 화면 칸이 없다.** 화면을 빠뜨려도 아무것도 막지 않는다.
3. **화면이 마지막 조각이다.** kernel 이 판정하고 client 는 그리기만 한다 (plan 18). 그래서 기획은 port, adapter, 정책,
   소비자, 화면 순서로 쓴다. 사용자는 뒷단이 끝난 뒤에 처음 본다. 중간에 방향이 바뀌면 화면은 생기지 않는다.
4. **기획 PR 에 mock 을 둘 자리가 없다.** 기획 PR 은 문서만 바꾼다. mock 은 `desktop/` 코드이다.

1 과 4 는 구조로 고친다 (§5.2 – §5.4). 2 와 3 은 규칙과 검사로 고친다 (§5.5, §5.6).

## 5. 설계

### 5.1 원칙

- 화면은 kernel 의 답을 그린 것이다 (plan 18 의 얇은 client). 그러므로 kernel 의 답을 가짜로 주면 화면이 나온다.
- mock 은 실제 renderer 위에서 돈다. 화면의 복사본을 만들지 않는다.
- mock 화면은 호스트에 닿지 않는다. renderer 의 바깥 경계(`window.akra`)를 통째로 `ScenarioBridge` 로 바꾸므로, Gateway 도
  main 의 IPC 도 쓰지 않는다.
- 답을 만드는 코드는 하나이다. 브라우저, Electron 캡처, 구현 뒤의 가짜 Gateway 가 모두 시나리오의 같은 `answer` 와
  `stages` 를 부른다.

### 5.2 화면 시나리오 파일

- 자리: `desktop/scenarios/<plan 번호>-<이름>.ts`. 예: `desktop/scenarios/43-dot-delegation.ts`.
- 형식은 TypeScript 이다. JSON 이 아니다. 그래서 `tsc` 가 가짜 답의 모양을 검사하고, 답을 함수로 적을 수 있다.
- 내용:

| 칸 | 뜻 |
| --- | --- |
| `answer` | `(method, params, stage)` 를 받아 JSON-RPC 답 (`result` 또는 `error`) 을 돌려주는 함수이다. 같은 method 도 params 와 단계에 따라 다르게 답한다 (예: `akra/kernel/query` 의 `query.type` 과 `id`). 답이 없으면 바탕 답을 쓰고, 그것도 없으면 JSON-RPC 오류이다 |
| `stages` | 단계 목록이다. 단계마다 이름, 들어갈 때 보낼 알림, 앱이 뜬 뒤 누르거나 스크롤할 `data-testid` (`steps`, 예: 목록의 항목), 기대 화면 (보여야 할 글자와 `data-testid`) 을 가진다. 예: 보냄 → 병렬 진행 → 결과 |
| `bridge` | main 이 답하던 기능 멤버의 가짜 값. 예: `gitStatus`, `dots.list`. 화면 시나리오(길 A, B)에서만 쓴다 |
| `label` | 화면 위 띠에 보일 이름. 예: "plan 43 · dot 위임" |
| `ui` | 앱을 띄우기 전에 놓을 화면 상태이다 (S4 에서 더함). 연 옆 패널(`panel`)과 고른 작업 폴더(`homeCwd`)이다 |

- 바탕 답: 모든 시나리오는 `desktop/src/renderer/scenario/baseScenario.ts` 위에서 시작한다. 첫 접속과 앱 시작이 부르는
  것(`initialize`, `akra/gateway/info`, `thread/list`, `settings.get` 등)과 kernel 에 붙을 때 부르는 것(`akra/kernel/attach`,
  `attention` query)의 답이다. 빈 시나리오(`desktop/scenarios/empty.ts`)는
  바탕 답만으로 답이 없는 호출 0 건, console 오류 0 건으로 뜬다.
- 표 하나(method 마다 답 하나)로 두지 않는다. `loadReplayTable` 은 같은 method 의 첫 답만 남기므로 위임 화면을 재생할 수
  없다 (§3).
- 단계는 띠의 "다음 단계" 단추나 주소의 `?stage=<이름>` 으로 바꾼다. 단계를 바꾸면 페이지를 그 단계로 다시 연다. 앱이
  대화 목록(`thread/list`)의 마지막 쪽을 받은 뒤에 그 단계의 알림을 보낸다. 그 전에 보내면 목록이 알림의 결과를 덮는다.
- 아직 없는 kernel method 의 답은 그 기획이 제안하는 모양 그대로 적는다. 그 타입은 `desktop/src/shared` 에 두고
  "Proposed" 주석을 단다. 계약이 확정되면 생성 타입(`npm run generate:kernel-protocol`)으로 바꾼다.

### 5.3 실행 길

| 길 | 명령 | 무엇이 도는가 | 쓰는 곳 |
| --- | --- | --- | --- |
| A 브라우저 | `npm run scenario -- <이름>` | Vite 개발 서버와 실제 renderer 이다. `scenario.html` 이 `ScenarioBridge` 를 `window.akra` 로 놓고 실제 `App` 을 띄운다. 고치면 바로 다시 그린다 (HMR) | 기획과 화면 조각의 개발 |
| B Electron 캡처 | `npm run scenario:capture -- <이름> [--dev] [--out <폴더>]` | 빌드한 `scenario.html` 을 Electron 숨긴 창이 **preload 없이** 연다. 제품 main 이 아니라 IPC 처리기가 없는 `desktop/scripts/scenario-window.mjs` 가 창을 연다. `window.akra` 는 `ScenarioBridge` 이다. 그 창은 main 으로 IPC 를 보낼 길이 없다. 외부 요청, 페이지 이동, 새 창은 막고 센다. 그림은 1배율이다. 단계마다 기대 화면을 확인한 뒤 찍는다. `--dev` 는 Vite 개발 서버(StrictMode)를 연다 | 기획 문서의 캡처. 제품과 같은 Chromium 에서 본다 |
| 구현 뒤 화면 시험 | `npm run e2e` | 빌드한 앱, 실제 preload 와 main, 가짜 Gateway 이다. 가짜 Gateway 가 시나리오의 `answer` 와 `stages` 를 그대로 부른다. `bridge` 값은 쓰지 않는다 | 뒷단 조각이 끝난 화면의 회귀 시험 |

- 길 A 와 B 에는 Gateway, main 의 IPC, 데몬이 없다. 네트워크 요청도 없다.
- 길 A 와 B 에서 main 만 할 수 있는 기능(dot 창, 브라우저 패널, 터미널)은 "시나리오에 없음"으로 보인다. 그 화면은 구현 뒤
  화면 시험에서 본다.
- 구현 뒤 화면 시험의 비RPC 호출(git, 터미널)은 실제 main 이 한다. 지금 화면 시험의 격리를 그대로 따른다 (§9).
- 시나리오 화면에는 위에 `label` 띠가 항상 보인다. 캡처를 실제 동작으로 잘못 읽지 않게 한다.

### 5.4 mock 하기 쉬운 프론트엔드 구조 (규칙)

- **R1 경계는 하나:** renderer 의 바깥 경계는 `AkraBridge` 하나로 둔다. 지금도 그렇다. renderer 에 Node API 나 다른
  전역 통로를 더하지 않는다.
- **R2 가짜 bridge 는 전부를 구현한다:** `ScenarioBridge` 는 `AkraBridge` 를 `satisfies` 로 구현한다. `AkraBridge` 에
  멤버가 더해지면 `tsc` 가 `ScenarioBridge` 를 고치게 한다. 멤버는 세 종류로 나누고, 그 분류는 `ScenarioBridge` 안의 한
  곳에 둔다:
  - 생명주기: `on*` 구독은 해제 함수를 돌려준다. 해제한 뒤에는 그 함수를 부르지 않는다. `ready` 는 연결 상태
    `connected` 를 알린다. `report*` 처럼 main 에 알리기만 하는 멤버(`settings.reportWorking`,
    `vaultRestore.projectChanged` 등)는 아무것도 하지 않는다.
  - Gateway: `send` 는 시나리오의 `answer` 로 JSON-RPC 답을 만들어 `onMessage` 로 돌려준다. 답이 없으면 JSON-RPC 오류이다.
  - 기능: 시나리오의 `bridge` 에 값이 있으면 그 값을 쓴다. 없으면 `scenario_missing` 오류로 거부한다.
- **R3 새 화면은 props 로 받는다:** 새 컴포넌트는 데이터와 동작을 props 로 받는다 (`DelegationPanel` 의
  `DelegationActions` 처럼). store 와 `window.akra` 는 연결하는 바깥 컴포넌트에서만 읽는다. 이미 있는 28개 파일은 그
  파일을 고칠 때만 옮긴다. 이 계획이 한꺼번에 고치지 않는다.
- **R4 화면은 데이터로 켠다:** 제안 화면을 켜는 별도 플래그를 두지 않는다. 새 값이 있을 때만 그린다. 실제 kernel 이 그
  값을 보내기 전에는 사용자에게 보이지 않는다. 새 method 를 부르는 화면은 "없는 method" 오류에서 아무것도 그리지
  않는다. 기획을 버리면 그 기획의 "사용자 화면" 절에 적은 파일을 지운다.
- **R5 답의 타입이 먼저이다:** 화면 조각은 새 답의 타입을 먼저 `src/shared` 에 둔다. 시나리오, `desktopSession`, 컴포넌트가
  같은 타입을 쓴다. 뒷단 조각이 끝나면 생성 타입으로 바꾼다.

### 5.5 기획 문서 규칙

- 대상: 이 계획 뒤에 새로 쓰는 기획 (번호 44 다음부터).
- 기획 문서에 `## 사용자 화면` 절을 둔다. 내용:
  - 시나리오 파일 경로
  - 걸어 보는 길 3 – 5 단계 ("무엇을 누르면 무엇이 보인다")
  - 캡처 (Q-44-2 에 따른다)
  - 이 기획이 더하는 화면 파일 목록 (R4 의 정리용)
- 화면이 없는 기획 (예: CI, 문서 체계)은 `## 사용자 화면` 아래에 `화면 없음: <이유>` 한 줄을 적는다.
- 검사 스크립트의 규칙:
  - 절에 다음 둘 중 하나가 꼭 있다: (a) 이유가 빈칸이 아닌 `화면 없음: <이유>`, (b) `desktop/scenarios/` 아래에 실제로 있는
    파일의 경로. 둘 다 없으면 실패한다. 절 제목만 있으면 실패한다.
- 타입 검사: `desktop/scenarios/**/*.ts` 를 `tsconfig.web.json` 의 `include` 에 넣는다. 그래서 기획 문서가 가리키지 않는
  시나리오도 `npm run check` 가 검사한다.
- 음성 시험: 절 제목만 있는 문서, 없는 시나리오 경로, 답의 타입이 틀린 시나리오가 각각 실패한다.
- 캡처 (Q-44-2): `docs/plan/screens/<기획 번호>-<이름>.png`, 기획 하나에 한 장, 200 KB 이하이다.
- 자리 (S3 에서 정함): 검사는 `desktop/scripts/check-plan-screens.mjs` 이다. 단위 시험은 `desktop/test/planScreens.test.ts`
  이고, 시나리오 타입의 음성 시험은 `desktop/test/scenarioBridge.test.ts` 의 `@ts-expect-error` 이다 (`npm run check`).
  Dev Gate 는 문서만 바뀐 PR 에서 lane 을 돌리지 않는다. 그래서 `docs/plan/`, `desktop/scenarios/` 가 바뀐 PR 에서는 따로
  workflow `Plan Screens` 가 검사를 돌린다. 이 검사를 필수 검사로 할지는 저장소 규칙 설정에서 정한다.

### 5.6 조각 순서 규칙

1. 기획 PR: 문서와 시나리오와 화면을 같이 넣는다 (Q-44-3). 리뷰하는 사람은 명령 하나로 화면을 본다.
2. 뒷단 조각: 시나리오의 가짜 답을 하나씩 실제 kernel 답으로 바꾼다. 화면은 이미 있으므로 사용자는 조각마다 차이를 본다.
3. 마지막 조각: 시나리오는 지우지 않는다. 가짜 Gateway 가 읽는 화면 시험의 fixture 로 남는다.

이 순서는 "kernel 이 판정한다" 원칙을 바꾸지 않는다. 시나리오는 kernel 의 답을 대신할 뿐이다. 판정을 renderer 에 두지 않는다.

### 5.7 블루프린트

- 사용자 결정 (2026-12-16): 나중에 지운다.
- 조건: [plan 33 §8](33-akra-desktop-user-flows.md#8-순서와-검증) 의 남은 화면(V1 – V5)을 시나리오로 옮긴 뒤 지운다.
- 지울 것: `desktop/src/renderer/blueprint/`, `blueprint.html`, `desktop/scripts/blueprint.mjs`, `package.json` 의
  `blueprint` 명령, main 의 `BLUEPRINT` 분기, `electron.vite.config.mts` 의 `blueprint` 입력, `test/blueprintFlow.test.ts`.
- R10 의 "블루프린트는 계속 mock 으로 둔다" 규칙은 이때 바꾼다.
- plan 35 는 블루프린트를 판정의 기준 화면으로 쓰자고 제안한다 (J-07, V4). 지우기 전에 그 역할을 시나리오의 캡처로 바꾼다.

### 5.8 plan 35 와의 관계

- plan 35 는 화면을 판정하는 고리이다 (모으기, 판정, 고치기, 다시 보기). 이 계획은 판정할 화면을 기획에서 만든다.
- 길 B 의 캡처는 plan 35 의 방법(상태 지문, `capturePage`)을 쓴다. 두 계획 중 먼저 구현하는 쪽이 캡처 코드를 만들고,
  다른 쪽이 다시 쓴다.
- plan 35 V4 의 상태 fixture (빈 목록, 오류, 끊김 등)는 시나리오로 만든다. 같은 형식을 두 계획이 같이 쓴다.

## 6. 조각과 견적

| 조각 | 내용 | 통과 기준 | 일 | 먼저 |
| --- | --- | --- | --- | --- |
| S1 **구현됨** | `ScenarioBridge` (R2 의 세 종류), `scenario.html`, `npm run scenario`, 시나리오 형식 (`answer`, `stages`), 빈 시나리오, `tsconfig.web.json` 의 `include` | 빈 시나리오에서 실제 `App` 이 브라우저에 뜬다. console 오류 0, 네트워크 요청 0. `StrictMode` 의 두 번 마운트 뒤에도 살아 있는 구독의 수가 늘지 않는다. 없는 method 는 JSON-RPC 오류, 없는 기능 멤버는 `scenario_missing` 이다. 제품 번들에 `ScenarioBridge` 가 없다. 단위 시험 (vitest) | 1.5 – 2.5 | - |
| S2 **구현됨** | `npm run scenario:capture`: preload 없는 숨긴 창, 페이지 이동과 새 창 막기, 단계마다 캡처 | 창의 `webPreferences.preload` 가 없다. main 이 그 창에서 받은 IPC 가 0 건이다. 실제 git, 터미널, 외부 이동에 닿은 호출이 0 건이다. 모든 캡처에 `label` 띠가 있다. 단계마다 기대 글자와 `data-testid` 가 보인다 | 1 – 2 | S1 |
| S3 **구현됨** | 기획 검사 스크립트, 음성 시험 3 개 (§5.5), workflow `Plan Screens` | 음성 시험 3 개가 각각 실패를 낸다. 이미 있는 기획 문서에서는 실패하지 않는다 | 0.5 – 1 | S1 (`include`) |
| S4 **구현됨** | 첫 적용: plan 43 시나리오와 plan 43 문서의 "사용자 화면" 절 | §7 의 단계마다 기대 글자와 `data-testid` 를 길 A 와 길 B 에서 **따로** 확인한다. 상태 지문끼리만 비교하지 않는다 (두 길이 같이 빈 화면이어도 통과하는 것을 막는다) | 1 – 2 | S1, S2 |
| S5 | 블루프린트 지우기 (사용자 결정: 나중) | plan 33 의 V1 – V5 화면이 시나리오로 열린다. §5.7 의 파일이 없다 | 2 – 3 | S4 |
| S6 | 가짜 Gateway 가 시나리오의 `answer` 와 `stages` 를 부른다 (구현 뒤 화면 시험) | 첫 기획의 뒷단 조각이 끝날 때 한다. 같은 시나리오로 길 A 와 화면 시험이 같은 단계 기대를 통과한다 | 0.5 – 1 | S4 |

S1 – S4 는 4 – 7.5 일이다. S5 와 S6 은 때가 되면 따로 한다.

## 7. 첫 적용: plan 43 시나리오

plan 43 의 dot 위임이 첫 대상이다. 구현 (S4, 2026-12-16): `desktop/scenarios/43-dot-delegation.ts` 이다. 화면과 화면에서 찾은
것은 [plan 43 §13](43-dot-delegation-backend.md#13-사용자-화면) 에 적는다. 단계마다 기대 글자와 `data-testid` 를 시나리오에
적는다:

1. `sent`: 위임 패널을 연다. 위임 하나가 `dot_room` 백엔드로 보인다. 상태는 지금의 위임 상태 이름 "실행 중"이다
   (보낸 것은 시도의 `accepted` 로 보인다).
2. `parallel`: dot 이 일을 나눈다. 하위 작업 2개가 같은 시간대에 진행 중으로 보인다. 각 줄에 모델과 effort 가 있다. 이
   값을 실제로 읽을 수 있는지는 [plan 43 M0-2](43-dot-delegation-backend.md#6-m0-측정-게이트) 가 확인한다. 읽을 수 없으면
   이 줄은 빠진다.
3. `result`: 결과가 온다. 받은 메시지 하나가 결과로 고정된다. 계정 사용량 변화 신호가 보인다 (값 또는 `unknown`).
4. `account-mismatch`: 보내기 직전 확인에서 계정이 다르다. 같은 시나리오의 넷째 단계로 두었다 (명령 하나로 다 본다). 위임이 `awaiting_human` 으로 멈추고 이유
   `dot_account_mismatch` 가 보인다.

`akra/kernel/query` 는 하나의 method 이다. 그래서 `answer` 가 `query.type` (`delegations`, `delegation`,
`delegation_result`, `delegation_backends`) 과 단계에 따라 다른 답을 준다.

이 화면이 plan 43 P5 (Desktop) 를 맨 앞으로 옮긴다. P1 – P3 은 이 시나리오의 답을 실제 답으로 바꾼다.

## 8. 사용자 화면

화면 없음: 이 계획은 개발 절차와 도구를 만든다. 제품 화면을 더하지 않는다. 이 규칙으로 만드는 첫 화면은 §7 의
plan 43 시나리오이다 (S4).

## 9. 안전

- 길 A 와 B 는 Gateway 에 접속하지 않고 main 의 IPC 도 쓰지 않는다. 길 B 의 창에는 preload 가 없다. 그래서 실제 git,
  터미널, 브라우저, 외부 탐색에 닿지 않는다. S2 가 이것을 호출 수로 시험한다.
- 구현 뒤 화면 시험은 가짜 Gateway 에만 접속한다. 비RPC 호출은 지금 화면 시험의 격리를 따른다: 임시
  `AKRA_DESKTOP_USER_DATA`, `AKRA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, 그리고 격리한 git 저장소이다.
- 어느 길도 실제 Gateway 와 codex 에 닿지 않는다. 턴을 만드는 요청이 나갈 길이 없다 (D-13).
- 시나리오의 값은 모두 지어낸 값이다. 실제 계정, 실제 dot 이름, 실제 대화를 넣지 않는다.
- `ScenarioBridge` 는 시나리오 진입점(`scenario.html`)에서만 쓴다. 제품 진입점(`index.html`)은 이것을 가져오지 않는다.
  S1 의 시험이 제품 번들에 `ScenarioBridge` 가 없는지 확인한다.

## 10. 위험

| 위험 | 대응 |
| --- | --- |
| 시나리오가 실제 kernel 과 달라진다 | 답의 타입을 같이 쓴다 (R5). 구현이 끝나면 시나리오는 화면 시험의 fixture 가 되어 계속 돈다 (S6) |
| 버린 기획의 화면 코드가 남는다 | 데이터로만 켜지므로 보이지 않는다 (R4). 기획 상태가 반려로 바뀌면 "사용자 화면" 절의 파일 목록을 지운다 |
| 길 A 와 B 에서 main 기능이 없다 | "시나리오에 없음"으로 보인다. 그 화면은 구현 뒤 화면 시험에서 본다 |
| 두 길이 같이 빈 화면인데 시험이 통과한다 | 상태 지문 비교만 하지 않는다. 단계마다 기대 글자와 `data-testid` 를 확인한다 (S4) |
| mock 화면을 완성된 기능으로 오해한다 | `label` 띠가 항상 보인다. 캡처에도 찍힌다 |
| 캡처가 저장소를 키운다 | Q-44-2 의 상한을 검사 스크립트가 지킨다 |
| `AkraBridge` 가 커질수록 `ScenarioBridge` 도 커진다 | 분류는 세 종류이다. 기능 멤버의 기본은 `scenario_missing` 거부 하나이다. 멤버마다 코드를 쓰지 않는다 |

## 11. 결정

| ID | 질문 | 상태 |
| --- | --- | --- |
| Q-44-1 | 블루프린트를 지우는가 | **결정 (2026-12-16):** 나중에 지운다 (S5) |
| Q-44-2 | 캡처를 저장소에 넣는가 | **결정 (2026-12-16):** 넣는다. 기획 하나에 그림 1장, 1배율, 200 KB 이하이다 (`docs/plan/screens/`). 나머지는 명령으로 다시 만든다 |
| Q-44-3 | 시나리오와 화면을 기획 PR 에 같이 넣는가 | **결정 (2026-12-16):** 같이 넣는다. 기획과 그 화면은 한 결과이다. 그 PR 에서 Desktop 검사가 돈다 |
| Q-44-4 | 이미 있는 기획(34 – 43)에도 규칙을 쓰는가 | 권장: 쓰지 않는다. 구현을 시작하는 기획만 첫 조각으로 화면 조각을 넣는다 |

## 12. 확인한 것과 확인하지 않은 것

S1 – S3 에서 확인한 것 (2026-12-16, macOS):

- renderer 는 Electron 없이 Vite 개발 서버만으로 뜬다 (`npm run scenario -- empty`).
- preload 없는 Electron 창에서 빈 시나리오가 뜬다. IPC 0 건, 막은 외부 요청 0 건, console 오류 0 건, 그림 1280×768.
- 개발 서버(StrictMode 의 두 번 마운트)와 빌드에서 살아 있는 구독의 수가 같다 (12 개 경로, 각 1).
- 제품 빌드(`electron-vite build`)의 `out/renderer` 에 시나리오 코드가 없다. 시나리오는 `scenario-out/build` 에 따로 빌드한다. 캡처는 `scenario-out/captures` 에 쓴다. 둘 다 패키징이 넣는
  `out/**` 밖이다.
- 블루프린트는 지금도 빌드된다 (`out/renderer/blueprint.html`).

S4 에서 확인한 것 (2026-12-16, macOS):

- `43-dot-delegation` 의 네 단계가 길 A (시스템 Chrome 159, Vite 개발 서버)와 길 B (Electron 캡처, 빌드와 `--dev`)에서 따로
  통과한다. 두 길 모두 console 오류 0 건, 답이 없는 호출 0 건이다. 길 A 확인은 저장소 밖의 일회용 스크립트로 했다.
- 위임 상세는 목록의 항목을 눌러야 열린다. 그래서 단계에 `steps` 를, 시나리오에 `ui` 를 더했다.
- Playwright 의 "보임"은 스크롤 밖의 요소도 보인다고 센다. 첫 `result` 그림에는 결과 글이 없었는데 캡처가 통과했다 (리뷰가 찾음).
  그래서 캡처는 기대 화면이 그림 범위(창과 스크롤 영역)와 겹치는지도 본다. 단계는 `{ scroll: <testid> }` 로 그 범위에 가져온다.

확인하지 않은 것:

- Windows 와 Linux 에서의 캡처. CI 는 캡처를 돌리지 않는다.
- `Plan Screens` 를 필수 검사로 할지 (저장소 규칙 설정).
