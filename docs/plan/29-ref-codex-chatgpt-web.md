# 참고: codex-chatgpt-web 의 숨긴 브라우저 호출 조사

상태: **조사 기록**. 현재 제품 동작을 설명하지 않는다. 차용 순서는 **제안**이다. · 조사일: 2026-12-04 ·
상위: [plan 29 위임 실행](29-akra-delegated-execution.md) · 관련: [D3](29-d3-chatgpt-chat-backend.md),
[D7](29-d7-akra-tunnel-core.md)

## 범위와 원칙

| 항목 | 값 |
| --- | --- |
| 조사 대상 | [miuuyy/codex-chatgpt-web](https://github.com/miuuyy/codex-chatgpt-web) |
| 릴리스 | [v6.2.1](https://github.com/miuuyy/codex-chatgpt-web/releases/tag/v6.2.1) (2026-12-01) |
| 소스 commit | [`7e18e5217b468393b84dbd648fb26def90f468f1`](https://github.com/miuuyy/codex-chatgpt-web/tree/7e18e5217b468393b84dbd648fb26def90f468f1) |
| 라이선스 | MIT |
| Akra 기준 | `ca5c410e335915eb4d12681e707ed05c6fc25709` (`origin/dev`) |
| akra-tunnel-core 기준 | `e10ad9908a83e7d0bbb671d34522eb5d0c14ddec` (`desktop/package.json` 의 고정값) |

- 목적: Akra Desktop 의 ChatGPT 위임(숨긴 보기로 chatgpt.com 을 조작)에 문제가 많다. 같은 일을 오래 다듬은
  공개 프로젝트에서 숨긴 브라우저를 부르는 방법을 배워 차용할 부분을 고른다.
- 방법: 소스를 읽기만 했다. 그 저장소의 스크립트, 설치, 시험은 실행하지 않았다. 실제 ChatGPT 계정으로
  재현하지 않았다.
- 근거 등급은 [경쟁 조사 방법론](../competitive/methodology.md) 을 따른다. 따로 적지 않은 사실은
  `verified/source` 이다. 추정은 "추정" 이라고 적는다.
- 이 문서의 줄 번호는 위의 소스 commit 기준이다. 경로는 그 저장소의 상대 경로이다.

## 1. 요약

- 레퍼런스는 Electron API 로 페이지를 조작하지 않는다. launcher 창 안에 탭(`WebContentsView`)을 숨겨 두고,
  Playwright 를 CDP 로 그 탭 하나에 붙인다.
- 턴 하나를 약 6,000 줄의 페이지 규칙으로 실행한다 (`src/adapters/chatgpt-web/browser-worker.ts` 5,665 줄,
  `src/chatgpt-ui/*`). Akra 는 같은 일을 akra-tunnel-core 의 `chat-dom.mjs` 65 줄과 `chat.mjs` 221 줄로 한다.
- Akra 의 문제 대부분은 이 차이에서 온다고 본다 (추정). 가장 큰 후보는 숨긴 보기의 viewport, 입력 방법,
  완료 판정, 오류 감지이다 (§6).

## 2. 레퍼런스의 구조

```text
Codex 앱 / CLI
      │ loopback 의 Responses API
      ▼
launcher 가 소유한 데몬 (Bun)
  ├─ 공식 /models 통과 + ChatGPT Web 모델 추가
  ├─ ChatGPT browser worker (작업에 묶인 Electron 탭, 최대 5개)
  ├─ turn broker (full 모드)
  └─ stdio MCP 서버
            ▲
            │ 밖으로 나가는 OpenAI Tunnel (openai/tunnel-client)
            ▼
      ChatGPT 의 custom connector ("Codex Native2")
```

| 모드 | 메시지 보내기 | 로컬 Codex 도구 |
| --- | --- | --- |
| Browser-only | 자동 | 없음 |
| Full harness | 자동 | 있음 (MCP, tunnel) |
| Zero Risk | 사람이 붙여 넣고 보냄 | 있음 (별도 connector) |

방향: Codex 가 도구 루프를 가진다. ChatGPT Web 모델은 Codex 의 모델 목록에 들어가는 "모델" 이다.
도구는 Codex 가 자기 sandbox 와 승인 규칙으로 실행한다.

## 3. 사용자 요청 1건의 흐름

1. Codex 가 loopback 데몬에 Responses 요청을 보낸다 (`src/server.ts`).
2. 데몬이 helper 프로세스를 띄운다. helper 는 Electron 실행 파일을 `ELECTRON_RUN_AS_NODE=1` 로 실행한 것이다.
   통신은 stdio 의 JSON 줄이다. helper 는 15초 안에 `ready` 를 보내야 한다
   (`src/adapters/chatgpt-web/launcher-helper-client.ts`, `browser-helper-main.ts`).
3. helper 가 launcher 의 제어 서버에서 탭을 빌린다.
   - `127.0.0.1:0`, Bearer 토큰 (32바이트, `timingSafeEqual`), 본문 16 KiB 한도 (`launcher/electron/control-server.cjs`).
   - `POST /v1/turn/start` → `{surfaceId, tabId, reused, connectorBound}`. 시간 한도 30초.
   - 10초마다 `heartbeat`. 60초 동안 없으면 launcher 가 탭을 회수하고 데몬의 턴을 취소한다.
   - 끝에 `end {status, retain}`.
   - 찾는 방법: launcher 가 0600 descriptor 파일에 CDP 주소, 제어 주소와 토큰, 탭의 DevTools target ID 를 쓴다.
     읽는 쪽은 권한, 소유 uid, pid 생존을 확인한다 (`src/launcher-browser-host.ts`).
4. helper 가 `chromium.connectOverCDP` 로 붙는다 (`src/launcher-browser-host.ts:274`). 각 페이지에
   `Target.getTargetInfo` 를 보내 target ID 가 같은 탭 하나만 고른다. 그 탭에만
   `Emulation.setFocusEmulationEnabled` 를 켠다 (`:294`).
5. 턴의 순서 (`browser-worker.ts` 의 `runBrowserTurn`, 단계마다 시간 한도가 있다):
   1. 페이지 준비
   2. 모델과 effort 선택, 확인
   3. 이미 있는 turn ID 기록 (baseline)
   4. 프롬프트 입력
   5. 도구 턴이면 connector 선택
   6. Send 한 번
   7. 접수 증거 대기
   8. 250ms 마다 DOM 을 읽어 답을 흘려보냄
   9. 완료 판정, 탭 반납
6. 도구 호출: ChatGPT → tunnel-client → stdio MCP → broker (unix socket) → 데몬 → Codex 가 실행 → 결과가 같은
   ChatGPT 답 안으로 돌아간다 (§5).

## 4. 숨긴 브라우저 host

### 4.1 보기를 숨기는 방법

- 모든 탭은 launcher 의 `BrowserWindow` 의 `contentView` 에 넣은 `WebContentsView` 이다. 따로 창을 만들지 않는다.
- partition: `persist:codex-web-gpt-chatgpt`. `contextIsolation`, `sandbox`, preload 없음.
- 턴 탭은 `backgroundThrottling: false`. 턴 시작·끝에 `setBackgroundThrottling` 을 바꾼다.
- **숨기지 않고 화면 밖에 둔다** (`launcher/electron/browser-host.cjs:1713-1770`):
  - 주석: Electron 은 숨긴 `WebContentsView` 의 renderer viewport 를 0×0 으로 줄인다.
  - 그래서 돌고 있는 턴 보기는 `setVisible(true)` 이고, 좌표만 launcher 내용 영역 밖이다.
  - `enableDeviceEmulation({screenSize, viewSize, deviceScaleFactor: 0, scale: 1})` 로 실제 viewport 를 강제한다.
    주석: 숨긴 BrowserWindow 는 명시적인 viewport 가 필요하다.
  - emulation 은 `dom-ready`, 새 문서 이동, heartbeat 의 `refreshViewport` 때 다시 건다. CDP 세션을 닫으면
    emulation 이 풀릴 수 있기 때문이다.
  - 보기가 보이게 될 때도 크기를 바꾸지 않는다. 크기가 바뀌면 ChatGPT 가 모델 메뉴를 닫는다.
- 작업 전에 페이지에서 `innerWidth >= 320 && innerHeight >= 240` 을 확인한다 (`browser-worker.ts`).
- 기본 보기도 숨기지 않는다. 주석: Windows 에서 숨긴 보기는 원격 디버깅 target 목록에서 빠질 수 있다.

### 4.2 페이지를 조작하는 방법

- launcher 가 시작할 때 `remote-debugging-address=127.0.0.1` 과 빈 port 의 `remote-debugging-port` 를 켠다
  (`launcher/electron/main.cjs:1166-1167`).
- 모델 턴은 Playwright 가 CDP 로 한다. "CDP 로그인 port 없음" 은 로그인만 CDP 를 쓰지 않는다는 뜻이다.
- launcher 자신은 로그인 확인과 표식에만 `executeJavaScript` 를 쓴다. 10초 한도와, 이동·충돌·파괴 때 거절하는
  감싸기가 있다 (`browser-page-script.cjs`).
- helper 를 따로 두는 이유는 문서에 없다. 추정: 데몬은 Bun 이고 Playwright 는 Electron 의 Node 에서 돌린다.
  Playwright 가 멈춰도 데몬이 멈추지 않는다. launcher 가 같은 코드로 확인·조회를 할 수 있다.

### 4.3 탭 임대

- 대화 키: `sha256({threadId, modelId, reasoning, modelFamily, 마지막 compaction})`. compaction 뒤에는 새 탭이다.
- 같은 키와 같은 connector 의 `ready` 탭이 하나 있으면 다시 쓴다. 옛 helper pid 가 죽었으면 `turn_owner_lost`
  로 실패하고 다시 보내지 않는다.
- 최대 5개 (`src/adapters/chatgpt-web/concurrency.ts:6`). 실패한 탭, 그다음 가장 오래된 보관 탭을 먼저 지운다.
  둘 다 없으면 여섯째 턴은 실패한다. 계정 남용 감지를 피하려는 한도이다.
- 회수기 (5초 주기): 시작 중 120초, 돌고 있는데 heartbeat 60초 없음, 보관 30분.
- `render-process-gone`, `did-fail-load`, `destroyed` 는 탭을 지운다. `unresponsive` 는 기록만 한다.
- 턴 탭에서 로그인 화면으로 가는 이동이나 popup 은 막고 `authenticationRequired` 로 표시한다.

### 4.4 로그인

- 기본 보기의 `setWindowOpenHandler` 가 identity provider popup 의 `webContents` 를 임시 `WebContentsView`
  안으로 옮긴다. `window.opener` 가 유지된다. 허용 host 는 OpenAI, Google, Microsoft, Apple 의 고정 목록이다.
- 로그인 확인: 페이지 안에서 `fetch('/api/auth/session', {redirect: "error"})` 가 만료되지 않은 `user` 를 주고,
  새 대화의 composer 가 보여야 한다 (`launcher/electron/chatgpt-auth-session.cjs`). 750ms 주기, 180초 한도.
- 세션 잃음 감지: httpOnly 쿠키가 바뀌면 다시 확인한다. 턴 중에는 만료 알림과 로그인 화면 이동을 본다.
  결과는 HTTP 401 `chatgpt_sign_in_required` 이다.

### 4.5 신뢰성 기법

- 턴이 도는 동안 `powerSaveBlocker.start("prevent-app-suspension")`.
- 회수기 주기가 6배 이상 벌어지면 잠자기로 보고 임대 시간을 다시 잡는다.
- Cloudflare: `/backend-api/*` 의 403 + `cf-mitigated: challenge` 헤더를 챌린지로 본다
  (`browser-host.cjs:228`). 턴 중에는 새로 고치지 않는다.
- 공지 dialog 는 `modal-beacon` 하나만 닫는다.
- DOM 조회가 멈추면 CDP 연결을 닫고 viewport 를 다시 걸고 다시 붙는다 (최대 2번).

## 5. 페이지 안의 턴 실행

### 5.1 준비와 모델

- 새 대화: `https://chatgpt.com/` 또는 `?temporary-chat=true`. 임시 대화는 URL 로 고르고 토글을 누르지 않는다.
- composer 가 정확히 하나 보여야 한다. 그 뒤 세션 알림, 로그인 상태, 새 대화 URL 을 확인한다.
- 모델 선택: 메뉴를 열고, 열림을 `aria-expanded`/`data-state` 로 확인한다. 줄을 고르고 `aria-checked="true"` 를
  확인한다. effort slider 는 방향키로 한 칸씩 옮기고 칸마다 값을 확인한다.
- **Send 직전마다 다시 확인한다**: URL, 컨트롤 하나, 라벨 글, 메뉴 닫힘, 모델과 slider 값. 다르면 "보내지
  않았다" 로 실패한다.

### 5.2 입력

- `document.execCommand("insertText")` 를 페이지 안에서 쓴다. 먼저 composer 내용 전체를 선택한다
  (`browser-worker.ts:1830-1846`).
- CDP `Input.insertText` 를 쓰지 않는 이유 (`:3746-3750` 의 주석): ChatGPT 의 Lexical 플러그인이 이것을 실제
  타이핑으로 해석한다. Markdown 단축키가 backtick 을 코드 노드로 바꾸고 구분자를 지운다.
- 넣은 뒤 composer 의 글을 다시 읽어 정확히 비교한다 (10초). 다르면 `prompt_attachment_integrity` 이다.
- 실패하면 Escape, 전체 선택, Backspace 로 비우고 빈 것을 확인한다.
- 크기 한도는 보내기 전에 검사한다. composer 글자 한도는 모델마다 다르다 (Instant 211,256, medium/high 500,000).
- 파일: `input[data-testid="upload-photos-input"]` 에 메모리 버퍼로 넣고, 미리보기와 서버 처리 완료 사건을
  확인한다.

### 5.3 보내기와 접수

- Send 를 한 번 누른다. 누름과 접수 증거 대기를 경쟁시킨다.
- baseline 은 문서가 보인 모든 turn ID 의 이력이다. 페이지 안의 `MutationObserver` 가 이력을 모은다. 가상 스크롤로
  지워진 옛 turn 도 옛 것으로 센다.
- turn ID: `[data-turn-id-container]`, `data-turn-id`, `[data-turn-key]` (`src/chatgpt-ui/turns.ts`). 없거나
  겹치면 실패한다.
- 접수 증거: 새 user ID → 새 assistant ID → Stop 버튼 → MCP 도구 호출. 새 turn 이 둘 이상이면 실패한다.
- 단계 `prepared` → `send_activated` → `accepted`. `send_activated` 뒤의 실패는 `chatgpt_submission_ambiguous`
  이고 다시 시도하지 않는다. 표식 글은 쓰지 않는다. 도구 턴만 turn token 이 글에 들어간다.

### 5.4 답 읽기와 완료

- 250ms 마다 `page.evaluate` 로 snapshot 하나를 만든다. 네트워크는 `POST /backend-api/f/conversation` 의
  살아 있음과 거절 분류에만 쓴다. 글과 완료는 DOM 이 정한다.
- 답 영역: `.markdown`, DIL renderer root, `[data-markdown-text-style="assistant-message"]`. 상태 줄과 추론
  영역의 글은 답이 아니다.
- Markdown: Turndown + GFM 으로 바꾼다. 블록은 750ms 안정 뒤에 내보낸다. 이미 내보낸 블록이 바뀌면
  `browser_stream_inconsistent` 로 실패한다. CodeMirror 코드 블록은 다시 만든다.
- 완료 (`browser-worker.ts`):
  - 답이 있고 비어 있지 않다.
  - Stop 이 없다. Stop 은 test ID 또는 아이콘 SVG path 로 찾는다 (`src/chatgpt-ui/composer.ts:45-55`).
    언어와 관계없다.
  - 완료 버튼이 마지막 답 뒤에 있다: `button[data-testid="copy-turn-action-button"]` 또는
    `[data-turn-key] .turn-action-controls button` (`src/chatgpt-ui/turns.ts:10`).
  - 글과 HTML 이 2초 동안 같다. 도구 호출이 진행 중이 아니다.
- 멈춤: 답 DOM 60초 없음, 완료된 빈 답 10초, 완료 버튼 없이 10분 변화 없음. Stop 이 보이거나 SSE 가 열려
  있으면 시계를 멈춘다.

### 5.5 오류

| 상황 | 감지 | 결과 |
| --- | --- | --- |
| 요청 한도 | "Too many requests" dialog (여러 언어) | 429, 다시 시도 안 함 |
| 세션 만료 | 알림 글, launcher 의 `end` 응답 | 401 |
| "Something went wrong" | 글 또는 `regenerate-thread-error-button` test ID. 다시 생성은 누르지 않는다 | 502, 다시 시도 |
| 전달 시간 초과 | 묶인 turn 안의 알림 글, Stop 없음 | 503, 다시 시도 |
| 사용 한도 | "Stopped thinking" 상태 라벨, 잠긴 effort 칸 | 명시 오류 |
| 너무 긴 메시지 | 413, SSE `input_too_large`, 알림 글 | 400 |
| Cloudflare | `cf-mitigated: challenge` | 명시 오류 |
| 도구 승인 | `Allow ChatGPT to use <앱>?` dialog | 기본은 사람 대기 60초 후 403. 선택 옵션일 때만 "Allow once" 를 누른다 |

다시 시도할 수 있는 오류는 탭을 버리고 새 페이지로 다시 한다 (키마다 3번, 30분).

### 5.6 진단

- 단계마다 `NN-<checkpoint>.json` 을 쓴다. 개수, 사각형, 글자 수, 역할, ARIA 상태만 담는다. 메시지 글은 담지 않는다.
- `uiVariants`: 알려진 selector 마다 붙은 수와 그려진 수 (최대 40개).
- 화면 캡처는 `CODEX_CHATGPT_WEB_BROWSER_DIAGNOSTICS=1` 일 때만 한다.
- `src/chatgpt-ui/README.md` 가 화면 변형마다 날짜, 출처, 시험을 표로 기록한다. 시험은 정리한 HTML 사본
  (`tests/fixtures/chatgpt-*.html`) 을 쓴다.

## 6. tunnel 과 MCP

### 6.1 tunnel-client

- 공식 `openai/tunnel-client` 0.0.16 을 받아 `SHA256SUMS.txt` 와 `--version` 으로 확인한다 (`src/tunnel.ts`).
- 열쇠는 "Tunnels Read + Use" 권한의 API 키이다. 인자로 넘기지 않고 `--runtime-api-key file:<경로>` 로 넘긴다.
- 실행: `runtimes connect --alias … --profile … --tunnel-id … --runtime-api-key file:… --mcp-command …`.
  환경 변수 `MCP_STDIO_SEND_INITIALIZED_NOTIFICATION=true` 를 준다 (`src/tunnel.ts:289`,
  `launcher/electron/runtime-supervisor.cjs:1094`). 주석: 다른 대화가 공유 MCP 서버를 부르기 전에 초기화를
  끝낸다.
- 프록시: 명시한 환경 변수가 먼저이다. 없으면 Electron `session.resolveProxy()` 의 첫 경로를 쓴다. 조회
  실패는 직접 연결로 넘어가지 않고 실패한다.
- **상태는 로컬 명령으로만 본다** (`runtime-supervisor.cjs:646-650`):
  - 주석: `runtimes status` 는 저장된 키가 있으면 control plane 을 원격 조회할 수 있다.
  - 대신 `runtimes cleanup --json` (로컬 dry run, `--apply` 없이는 지우지 않음) 으로 상태를 읽는다.
  - `runtimes list --json` 으로 health URL 을 찾고 `/healthz`, `/readyz` 를 부른다.
  - `/api/logs` 에서 최근 2분의 MCP 502 (`initialize`, `tools/call`) 를 찾으면 바로 비정상으로 본다.
- 감시: 10초 주기. 3번 연속 실패 또는 MCP 502 면 다시 시작한다. 60초에 5번을 넘으면 `failed`.

### 6.2 MCP 와 턴 묶기

- MCP 서버는 tunnel-client 가 띄우는 stdio 자식이다. 도구: `codex_exec`, `codex_write_stdin`,
  `codex_apply_patch`, `codex_view_image`, `codex_tool_inventory`, `codex_tool_call`.
- 모든 도구가 `turn_token` 을 받는다. 데몬은 메시지마다 `turn_` + 24 랜덤 바이트 토큰을 만들고 프롬프트에
  "이 답의 모든 도구 호출에 바꾸지 말고 넘겨라" 라고 넣는다 (`src/adapters/chatgpt-web/prompt.ts:660`).
- broker 는 토큰으로 턴을 찾는다. 끝난 턴의 토큰은 따로 알려 거절한다.
- 도구 호출 하나는 Codex 의 native function call 이 된다. Codex 가 자기 sandbox 와 승인 규칙으로 실행하고, 결과가
  MCP 응답으로 같은 ChatGPT 답에 돌아간다.
- 호출 한도는 90초이다. 주석: tunnel 의 명령 한도가 2분이고, tunnel 시간 초과는 오래 사는 stdio 연결을 망친다.

### 6.3 connector 선택

- 사용자가 Developer Mode 를 켜고 이름이 정확히 `Codex Native2` 인 connector 를 만든다 (Authentication: None,
  Allow all actions).
- 고르기: composer 에 `@codex` 를 25ms 간격으로 친다 → 이름이 정확한 줄 → ArrowDown + Enter → 표시 확인
  (`[data-id^="plugin:"][data-keyword=<이름>]` 또는 `[app-mention-display-name=<이름>]`). 목록이 낡았으면 페이지를
  한 번 새로 고친다.
- 임시 대화에서 connector 가 없으면 "임시 대화를 끄라" 고 알린다.

## 7. Akra 와의 차이

| # | 영역 | Akra 지금 | 레퍼런스 | 영향 |
| --- | --- | --- | --- | --- |
| H1 | 숨긴 보기의 viewport | `BaseWindow({show:false})` 안의 보기 ([`delegatedChatWindow.ts`](../../desktop/src/main/delegatedChatWindow.ts) 79줄). plan 29 는 Akra Desktop 에서 숨긴 경우를 시험하지 않았다고 적는다 | 보기는 보이게 두고 좌표만 화면 밖. `enableDeviceEmulation` 으로 viewport 강제. 작업 전 크기 확인 (§4.1) | **높음.** 0×0 이면 `chat-dom.mjs` 의 `visible()` 이 버튼을 찾지 못해 준비가 되지 않는다. akra-tunnel 의 "화면 밖 보기는 DOM 갱신이 멈춘다" 는 기록은 emulation 없는 경우로 본다 (추정) |
| H2 | focus | `focus()` 는 아무것도 하지 않는다 ([`delegatedChatPage.ts`](../../desktop/src/main/delegatedChatPage.ts) 37줄) | CDP focus emulation | **중간.** `webContents.insertText` 는 focus 된 frame 에 넣는다. 창이 focus 를 받은 적 없으면 글이 안 들어갈 수 있다 (미시험) |
| I1 | 입력 | `webContents.insertText` (`delegatedChatPage.ts` 35줄) | 페이지 안 `execCommand("insertText")`, 전체 선택 후 교체, 정확한 다시 읽기, 실패 시 비우기 (§5.2) | **높음.** Electron `insertText` 도 CDP `Input.insertText` 와 같은 입력 경로로 본다 (추정). 코드가 든 지시는 비교에 실패해 `not_sent` 가 되고 초안이 composer 에 남는다 |
| O1 | 완료 판정 | 버튼 이름 `regenerate response\|read aloud\|응답 다시 생성\|소리 내어 읽기` (`chat-dom.mjs` 30줄) | `copy-turn-action-button` 또는 `.turn-action-controls button` + Stop 없음 + 2초 안정 | **높음.** 이름이 바뀌거나 언어가 영어·한국어가 아니면 끝나지 않는다 |
| O2 | Stop 판정 | test ID 또는 영어·한국어 이름 (29줄) | test ID 또는 SVG path | **중간.** 생성 중을 `unknown` 으로 본다 |
| O3 | 결과 글 | `.markdown` 의 `innerText` (28줄) | 답 영역만, 추론 제외, Turndown + GFM | **중간.** 코드 블록, 목록, 링크를 잃는다 |
| O4 | 오류 | alert/status 의 영어·한국어 글 3종 | §5.5 의 표 | **높음.** 한도에 걸리면 `unknown` 에 머문다 |
| O5 | 멈춤 | 없음. `maxResumes` 번 다시 열기만 | 단계 시간 한도, 60초·10분 기준 진단 | 중간 |
| B1 | 내 메시지 찾기 | 첫 줄 표식 `[akra-chat:<uuid>]` (`chat.mjs` 85줄). 모델도 본다 | turn ID baseline + 이력. 표식 없음 | 낮음~중간 |
| T1 | tunnel 상태 | `runtimes status --json`, 한도 1.2초 ([`delegatedTunnelStatus.ts`](../../desktop/src/main/delegatedTunnelStatus.ts) 34, 87줄) | 로컬 명령만 + MCP 502 로그 (§6.1) | **중간.** 상태가 `unknown` 으로 흔들릴 수 있다. "연결됨인데 도구 실패" 를 보지 못한다. Akra 의 tunnel-client 0.0.12 에서 측정하지 않았다 |
| C1 | ChatGPT 의 tunnel 호출 | 위임은 connector 를 고르지 않는다 (`chat-dom.mjs` 49줄 "Never select apps"). D3-5 미구현 | §6.3 의 선택 + turn token + broker 라우팅 | 기능 없음 |
| D1 | 진단 | 없음 | §5.6 | **높음 (간접).** 원인을 찾을 수 없다 |
| V1 | 시험 | 가짜 `PagePort` | 날짜 있는 HTML 사본 + 실제 브라우저 시험, 프로필·계정이 따로인 개발 launcher | **높음 (간접)** |

Akra 의 설계 원칙(한 번만 보냄, 결과를 모르면 `send_uncertain`, 다시 생성 버튼을 누르지 않음, 승인 화면은
사람에게)은 레퍼런스와 같다. 차이는 페이지를 읽고 쓰는 정밀도에 있다.

## 8. 차용 순서 (제안)

| 순서 | 항목 | 바뀌는 곳 | 크기 |
| --- | --- | --- | --- |
| 1 | H1 + D1: viewport 강제, 작업 전 크기 확인, 실패 때 구조 진단 1개 | Desktop `delegatedChatWindow.ts`, `delegatedChatPage.ts` | 작음. 원인이 보이게 먼저 한다 |
| 2 | I1: `execCommand` 입력, 정확한 다시 읽기, 실패 시 비우기 | akra-tunnel-core `chat-dom.mjs`, `chat.mjs` | 작음 |
| 3 | O1, O2, O4: 완료·Stop·오류 판정 교체. V1 의 HTML 사본 시험을 같이 | akra-tunnel-core | 중간 |
| 4 | T1: 로컬 상태 명령, MCP 502 로그 | Desktop `delegatedTunnelStatus.ts` | 작음 |
| 5 | O3: Markdown 변환. `turndown` 과 Node 쪽 DOM 파서가 의존성에 더해진다 | akra-tunnel-core | 중간 |
| 6 | C1: connector 선택, turn token, MCP 라우팅 | akra-tunnel (비공개), akra-tunnel-core, Desktop | 큼. 설계 먼저 |

D7 의 계약대로 DOM 을 읽는 코드는 akra-tunnel-core 에 둔다. Desktop 은 보기와 `PagePort` 만 바꾼다.

## 9. 차용하지 않을 것

- 원격 디버깅 port + `connectOverCDP`. port 에 인증이 없어 같은 사용자의 아무 프로세스가 로그인된 partition 에
  붙을 수 있다. Akra 는 `--remote-debugging` 이 있으면 위임을 끈다 ([`delegatedChatController.ts`](../../desktop/src/main/delegatedChatController.ts)).
  같은 CDP 명령은 port 가 없는 `webContents.debugger` 로 보낼 수 있다. akra-tunnel-core `chat.d.ts` 에 그 모양의
  `CdpPort` 가 이미 있다.
- 탭 5개 임대, 모델 선택, Bigger Context (큰 문맥을 2~6개 메시지로 나눔), Zero Risk. 지금 문제와 관계없다.
- 도구 호출 자동 승인. Akra 는 승인 화면을 `blocked` 로 사람에게 넘긴다.

## 10. 라이선스와 사용 범위

이 절은 MIT 문구와 저장소 파일만 근거로 한 판단이다. 법률 자문이 아니다.

- 오픈소스이다. 근거: 저장소 `LICENSE` (MIT), `package.json` 의 `"license": "MIT"`, 저작권 줄
  `Copyright (c) 2026 codex-chatgpt-web contributors`. `CONTRIBUTING.md` 에 CLA 같은 다른 조건이 없다.
- 허용: 사용, 복사, 수정, 합치기, 배포, 재라이선스, 판매. 상업 사용 포함. 공개 저장소(Akra,
  akra-tunnel-core)와 비공개 저장소(akra-tunnel) 모두 된다. 라이선스가 다른 프로젝트에 넣어도 된다. Akra 는
  `Akra ADE Source License 1.0` 이다.
- 조건은 하나이다. 코드를 복사하거나 상당 부분을 가져오면 저작권 줄과 MIT 허가 문구 전체를 같이 둔다.

| 쓰는 방법 | 의무 |
| --- | --- |
| 읽고 같은 기법을 우리 코드로 다시 쓴다 | 법적 의무 없음. 기법과 아이디어는 저작권 대상이 아니다. 출처 표시는 관례로 권한다 |
| 코드나 함수를 복사·수정해 넣는다 | 고지 필수 |

- 고지를 둘 곳:
  - akra-tunnel-core: `THIRD_PARTY_NOTICES.md` 의 항목을 고친다. 지금 문장 "does not include its ChatGPT browser
    automation" 을 지운다. 확인한 commit 과 가져온 파일을 적는다. 복사한 파일의 머리에 출처 한 줄을 권한다.
  - Akra 본체: 코드를 직접 복사하면 `THIRD_PARTY_NOTICES/PixiJS-MIT.txt` 와 같은 형식으로
    `THIRD_PARTY_NOTICES/codex-chatgpt-web-MIT.txt` 를 더한다.
- MIT 가 주지 않는 것:
  1. 보증. "AS IS" 이다.
  2. 상표. OpenAI, ChatGPT, Codex 의 이름과 로고, 그 프로젝트의 이름. Akra 를 그 프로젝트나 OpenAI 가 인정한
     것처럼 보이게 하지 않는다.
  3. 묶인 다른 라이선스. `LICENSES/` 의 Bun (MIT, 단 JavaScriptCore 는 LGPL-2), libnotify (LGPL-2.1),
     tiktoken (MIT). 이 바이너리를 가져오지 않으면 관계없다. 의존성(turndown, domino, playwright-core 등)은
     각자의 라이선스를 따른다. 이번에 그 패키지 파일은 확인하지 않았다.
  4. 시험용 HTML 사본의 원래 권리. `tests/fixtures/chatgpt-*.html` 은 ChatGPT 화면 구조를 다시 만든 조각이다
     (대화 내용 없음, 예: Stop 아이콘의 SVG path). MIT 는 그 프로젝트가 쓴 부분만 허가한다. 원래 마크업과
     아이콘은 OpenAI 의 것이다. 작은 구조 조각은 위험이 낮다고 보지만 확실하지 않다. 안전한 방법은 우리 계정에서
     직접 캡처해 만드는 것이다. `assets/demo.gif` 같은 화면 영상은 가져오지 않는다.
  5. ChatGPT 자동 조작의 허가. 코드 라이선스와 서비스 약관은 별개이다. 레퍼런스 README 도 비공식 브라우저
     자동화이고 자기 계정으로 OpenAI Terms of Use 에 맞게 쓰라고 적는다. 현재 약관 문구는 확인하지 않았다.
     위험은 계정 제재이다. plan 29 의 원칙(우회하지 않음, 로그인·챌린지·한도는 사람에게)이 이 위험을 줄인다.

## 11. 결정할 것

| ID | 질문 | 기본값 |
| --- | --- | --- |
| Q-REF-1 | 위임 보기 하나에만 `webContents.debugger` 를 허용하는가. H2, O4 의 네트워크 기반 감지, 파일 업로드 증거에 필요하다. 지금 `delegatedChatPage.ts` 는 debugger 를 금지한다 | **결정 (2026-12-04, 사용자 승인): 허용한다.** port 가 없는 `webContents.debugger` 로 한다. remote-debugging port 는 계속 쓰지 않는다 (§9). 같은 날 bearer 로 대화 기록(`/backend-api/conversation/<id>`)을 읽는 것도 승인했다. 적용은 [plan 37](37-chatgpt-thread-mirror-poc.md) §7 |
| Q-REF-2 | 코드를 복사하는가, 기법만 다시 쓰는가 | 기법을 다시 쓴다. 복사하면 §10 의 고지를 같은 PR 에 둔다 |
| Q-REF-3 | O3 에서 `turndown` 의존성을 받아들이는가. akra-tunnel-core 는 지금 runtime 의존성이 없다 | 정하지 않음 |

## 12. 확인하지 않은 것

- H1, H2, I1 은 레퍼런스 주석과 Akra 코드에서 한 추정이다. 실제 계정이 필요해 재현하지 않았다.
- 비공개 akra-tunnel 의 MCP 런타임이 도구 호출을 턴에 어떻게 묶는지 읽지 않았다.
- T1 은 레퍼런스 주석(tunnel-client 0.0.16)이 근거이다. Akra 가 쓰는 0.0.12 에서는 측정하지 않았다.
- 레퍼런스의 Zero Risk 흐름, `browser-response-structure.ts`, 시험의 대부분은 깊게 읽지 않았다.
