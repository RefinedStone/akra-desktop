# 37. ChatGPT 대화를 Akra thread 로 보이기 (임시 PoC)

상태: **Proposed (부분 구현)**. 임시 PoC 이며 정식 제품 기능이 아니다. 구현된 조각과 남은 조건은 §5.4, §6, §11, §13 에 구분한다. · 기준일: 2026-12-04 (Asia/Seoul) ·
기준 커밋: `18853ecc9` (`origin/dev`) · 결정: CDP(`webContents.debugger`)와 bearer 대화 기록 읽기를 허용한다
(사용자 승인 2026-12-04) · A0: 나머지 질문은 위임으로 권장안을 수용했다 (2026-12-04, §13) ·
관련: [plan 29 위임 실행](29-akra-delegated-execution.md), [D3 ChatGPT 채팅 백엔드](29-d3-chatgpt-chat-backend.md),
[D7 akra-tunnel-core](29-d7-akra-tunnel-core.md), [codex-chatgpt-web 조사](29-ref-codex-chatgpt-web.md),
[plan 17 결정](17-akra-desktop/03-decisions.md), [R7 Claude 백엔드](17-akra-desktop/roadmap/R7-claude-backend.md),
[plan 18 kernel](18-akra-kernel-architecture.md)

## 한 줄 요약

ChatGPT 웹 대화와, 그 대화가 tunnel 로 부른 로컬 도구를 Codex app-server 형식의 thread 로 다시 만들어 Desktop 에
보인다. 실행에는 Codex 를 쓰지 않는다. Gateway 뒤에 app-server 대역(shim) host 하나를 더한다. kernel 은 바꾸지 않는다.
Desktop 은 이 host 에 쓰기를 허용하는 작은 변경만 한다. shim host 가 제거 단위이다.

## 1. 사용자가 원하는 것 (요청 2026-12-04)

- 임시 기능으로 만든다. PoC 를 끝까지 완성하고, 나중에 지울 수 있어야 한다.
- codex-chatgpt-web 은 ChatGPT 웹을 프록시에 넣어 Codex 의 모델(API)로 쓴다. Akra 는 그렇게 하지 않는다.
- ChatGPT 를 서브에이전트로 쓴다. 대화 내용과 tunnel 에서 불린 명령으로 thread 를 다시 만들고, Desktop 이 받는 형식으로
  넣는다.
- 화면은 app-server(Codex)를 쓰는 thread 와 같다. 실행은 app-server(Codex)를 쓰지 않는다.
- akra-tunnel 이 브라우저로 모델과 effort 를 고르고 메시지를 보내는 방식은 아직 미성숙하다. codex-chatgpt-web 과
  oracle 에서 배운다.
- CDP 와 bearer 의 사용을 승인한다 (2026-12-04). 이 문서는 승인을 이렇게 적용한다.
  - CDP 는 위임 보기 하나에 붙인 `webContents.debugger` 로만 쓴다. remote-debugging port 는 열지 않는다. port 에는 인증이
    없어서 같은 사용자의 아무 프로세스나 로그인된 partition 에 붙을 수 있기 때문이다
    ([codex-chatgpt-web 조사](29-ref-codex-chatgpt-web.md) §9).
  - bearer 로 `/backend-api/conversation/<id>` 를 읽는다. 첫 경로는 이미 있는 Rust adapter 이다 (§4.6). 쓰기 요청은 보내지
    않는다.

## 2. 범위

### 2.1 목표

1. ChatGPT 대화 하나가 Desktop thread 하나이다. 사용자 메시지, 답, 도구 호출이 일반 thread 처럼 보인다.
2. Desktop composer 에서 보낸 메시지가 같은 ChatGPT 대화로 간다 (다중 턴).
3. 쉽게 지울 수 있다 (§9).

### 2.2 하지 않는 것

- Codex 모델 프록시 (codex-chatgpt-web 의 방식).
- plan 29 위임 경로의 변경. 위임은 그대로 둔다.
- kernel 결정 루프 참여 (자동 후속, planning, 병렬). kernel 은 PoC thread 를 모른다.
- Akra 자체의 승인, `turn/steer`, compaction, fork. 예외: ChatGPT 의 도구 승인 카드는 thread 의 승인 카드로 보이고,
  사용자의 선택을 페이지에 누른다 (Q-37-7, B9 #3218, C3 #3219).
- 카드 없이 멈춘 대화에 자동으로 후속 메시지를 보내는 것 (Q-37-8). 멈춤을 알리기만 한다.
- remote-debugging port. CDP 는 `webContents.debugger` 로만 쓴다.
- `backend-api` 로 대화를 쓰는 것 (메시지 보내기, 대화 만들기, 지우기). 송신은 페이지 화면으로 한다.
- 사용자가 chatgpt.com 에서 직접 시작한 대화의 수집. Desktop 에서 시작한 대화만 다룬다.

## 3. 전제 점검: 사용 한도

이 기능의 처음 동기는 "ChatGPT Chat 한도만 쓰고 Codex 한도는 쓰지 않는다" 였다. 이 전제는 이번 달에 깨진다.

- OpenAI Help Center 20001625 원문:
  "Starting in December, Plus, Pro, and Business plans' usage allowance will be shared across ChatGPT and Codex as we
  bring the agentic capabilities of Work into the main ChatGPT experience."
  "Instant chat will not draw from your usage."
- 사용량은 토큰으로 센다. 계정마다 적용 시점이 다르다. 일부 Pro 사용자는 2026-11-24 부터 시험 중이라는 2차 보도가 있다.
- connector(MCP) 호출을 따로 세는지는 공식 문서에 없다.
- Pro 모델은 Apps(MCP connector)를 쓰지 못한다는 보고가 여럿 있다. 공식 원문은 확인하지 않았다.

따라서 PoC 의 가치를 다시 정한다.

1. ChatGPT 화면의 모델과 기능을 Akra thread 안에서 쓴다.
2. Instant 턴은 한도를 쓰지 않는다.
3. 한도 통합이 계정에 오기 전까지는 Chat 한도를 쓴다.

한도 절약만으로는 이 PoC 를 정당화하지 못한다. §11 의 게이트 1 에서 다시 정한다.

2026-12-10에 확인한 웹 계정의 적용 범위는 [게이트 1 결과](#11-게이트와-중단-기준)에 기록했다.

## 4. 조사한 사실

### 4.1 Desktop 은 kernel 이 아니라 app-server wire 를 그린다

| 사실 | 근거 |
| --- | --- |
| Gateway 는 upstream 메시지 본문을 바꾸지 않는다 | `src/adapter/inbound/gateway/router.rs`: "메시지 본문은 바꾸지 않는다 (D-11)" |
| kernel 프로토콜에는 대화 흐름이 없다 | `docs/reference/architecture.md`: "The kernel protocol carries no conversation stream." |
| Desktop 화면 사본의 원본은 app-server 이다 | `desktop/src/renderer/conversation/transcript.ts`: "원본은 app-server 에 있다 (D-05)" |
| Desktop 타입은 Codex 가 만든 v2 타입이다 | `desktop/src/shared/protocol/generated/v2/`, `version.ts` 의 `codex-cli 0.171.0` |

결론: kernel 에 항목을 넣어도 Desktop 에 보이지 않는다. 항목을 넣을 자리는 app-server 자리이다.

### 4.2 대역을 둘 자리와 선례

- **R7 Claude 백엔드.** plan 17 은 이미 Codex 가 아닌 백엔드를 app-server 형식으로 붙이기로 했다: "Claude 는 app-server
  형식을 흉내 내는 백엔드로 붙인다" (`03-decisions.md` D-02, D-11, [R7](17-akra-desktop/roadmap/R7-claude-backend.md)).
  이 PoC 는 같은 방향의 두 번째 백엔드이다.
- **두 번째 host.** `CloudGatewayUpstream` (`src/adapter/outbound/app_server/cloud_upstream.rs`) 은 proxy 자식 프로세스
  없이 두 번째 host 를 만든다. 등록은 `src/composition/production.rs` 의 `build_other_hosts` 에서 한다. 이 함수는
  `AKRA_DOTS_CLOUD` 또는 `$AKRA_HOME/dots/cloud-enabled` 를 Gateway 시작 때 한 번 읽는다.
- **원격 host 쓰기의 선례.** cloud host 는 사용자가 대화별로 한 번 허락한 뒤 `turn/start` 등을 받는다 (D-19,
  `cloud_upstream.rs` 의 `ALLOWED_CLIENT_METHODS`). Desktop 에서는 `DotChat.tsx` 만 그 허락(`allowSending`)을 쓴다.
- **fake Gateway.** `desktop/test/fake-gateway/fakeGateway.ts` 는 기록한 응답을 재생하고, 시험이
  `sendAppServerNotification` 으로 알림을 넣는다. 원격 host 도 지원한다 (`remoteReceivedMethods`). A1 의 e2e 에 쓴다.
- **kernel port.** `InteractiveTurnRuntimePort` 는 Codex 가 아닌 구현을 받는다
  (`src/adapter/outbound/app_server/tests/conformance.rs` 의 `NonCodex`). 그러나 이 port 는 Desktop 화면에 닿지 않는다.
  PoC 는 이 port 를 쓰지 않는다.

### 4.3 Desktop 의 원격 host 는 지금 읽기 전용이다

| 사실 | 근거 |
| --- | --- |
| 원격 host 마다 읽기 전용 세션을 만든다 | `desktop/src/renderer/App.tsx` 의 `new DesktopSession(..., true)` |
| 읽기 전용 세션은 턴, 새 thread, 승인 응답을 보내지 않는다 | `desktop/src/renderer/session/desktopSession.ts` 의 `readOnly`, `assertWritable` |
| 원격 보기에는 composer 가 없다. 배너: "클라우드 · 읽기 전용입니다. 메시지를 보내지 않습니다." | `App.tsx` |
| 새 thread 는 local 세션으로만 만든다 | `App.tsx` |
| 원격 host 는 `remoteAgents` 가 켜져야 보인다. 기본은 꺼짐이고 Dots 클라우드와 함께 켜진다 | `desktop/src/renderer/session/uiStore.ts` (`akra.remoteAgents`) |
| 읽기 전용 원격 세션은 thread 를 `thread/read` 로 연다 | `desktopSession.ts` |

결론: Desktop 을 바꾸지 않으면 PoC host 의 thread 는 볼 수만 있고 말을 걸 수 없다. 목표 2 에는 Desktop 변경(A2)이
필요하다.

### 4.4 기존 결정과의 충돌

- **D-05** (`17-akra-desktop/03-decisions.md`): Project, Thread, Turn, Item, Section 같은 원본 데이터는 Codex app-server 가
  저장하고 소유한다. shim host 는 자기 thread 의 원본을 가져야 한다. 이 host 에만 예외를 둔다 (Q-37-1). R7 도 같은
  질문을 갖는다.
- **plan 29**:
  - "중간 대화는 없다" (`29-akra-delegated-execution.md`).
  - §16: "백엔드와의 다중 턴 대화" 는 범위 밖이다.
  - 미결정 표의 Q-D2-2 (`29-d2-codex-thread-backend.md`) 는 Codex thread 백엔드에 대한 질문이다. 기본값은 "보이지 않는다.
    위임 화면에서 연다" 이다.

  이 PoC 는 plan 29 를 고치지 않는다. 별도 기능으로 둔다 (Q-37-2).

### 4.5 지금의 위임 경로

| 항목 | 지금 | 근거 |
| --- | --- | --- |
| 작업 수 | 한 번에 하나, 대기 32 | `desktop/src/main/delegatedChatDriver.ts` |
| driver 연결 | Desktop 의 reverse RPC driver 는 local host 연결에만 생긴다 | `src/adapter/inbound/gateway/session.rs` (`delegation_driver = is_local.then(...)`) |
| 송신 | composer 를 다시 읽어 초안과 비교(공백 정규화)하고, 보내기 버튼이 정확히 하나일 때만 누른다. 다시 보내지 않는다 | `akra-tunnel-core` `chat-dom.mjs`, `chat.mjs` |
| 답 | 마지막 답의 `.markdown` `innerText` | `chat-dom.mjs` |
| 중간 답, reasoning, 도구 단계 | 버리거나 해시만 남긴다 | `chat-dom.mjs`, `legacy/continuation-dom.mjs` |
| 경고 감지 | 끊김 문구 4개, 실패 문구 3개, `load_failed`, 로그인, Cloudflare 챌린지 iframe, 승인 버튼(→ `blocked`) | `chat-dom.mjs` |
| connector 선택 | `chat` 경로에서 금지: "Never select apps". `legacy` 에는 `@` 입력, plugin 선택, chip 확인 코드가 있다 | `chat-dom.mjs`, `legacy/continuation-input.mjs`, `legacy/continuation-dom.mjs` |
| 정책 | `tool_access = "tunnel"` 거절: "tool access is unsupported" | `src/domain/delegation/policy.rs` |
| 페이지 함수 | "No debugger, generic Javascript IPC, or network inspection". 2026-12-04 의 승인으로 이 원칙을 바꾼다 (§7.1) | `desktop/src/main/delegatedChatPage.ts` |
| 페이지 이동 | submit 마다 `page.load(startUrl)` | `chat.mjs` |

### 4.6 bearer 대화 기록 읽기는 이미 있다

- `src/adapter/outbound/app_server/cloud_chats.rs` 는 `~/.codex/auth.json` 의 토큰으로 `GET /backend-api/conversations` 와
  `GET /backend-api/conversation/{id}` 를 읽는다. Desktop 사이드바의 "ChatGPT" 칸(`akra/chats/*`)이 이것을 쓴다.
- 토큰은 `curl -q --config -` 의 stdin 으로만 넘긴다. argv, 디스크, 로그에 남지 않는다.
- 이 서비스는 계정 단위로 기록 조회를 제한한다 (HTTP 429, 2026-11-20 실계정 확인). adapter 는 재시도 시각을 올리고,
  마지막 성공 값을 돌려준다.
- `ChatsPort` 는 user 와 assistant 의 글만 남긴다 (`src/application/port/outbound/chats_port.rs`). 도구 호출과 reasoning 을
  얻으려면 원본 기록을 돌려주는 읽기가 필요하다.
- 주의: `auth.json` 의 계정과 위임 보기의 로그인 계정이 같아야 한다. driver 의 계정 비교(`accountMatch`)를 쓴다.

### 4.7 akra-tunnel (비공개 저장소, master `3e6347b`, 2026-12-03)

- **도구 호출은 이미 대화 단위로 묶인다.** ChatGPT 는 도구 호출마다 `_meta["openai/session"]` (익명 대화 ID) 을 넣는다.
  akra-tunnel 은 이 값을 로컬 키로 HMAC 해서 `mcpSessionFingerprint` 와 `chatTag` (앞 12자)를 만든다.
- **감사 로그가 이미 도구 호출의 시간 기록이다.** 위치는 `logs/request-audit/*.jsonl` 이다.
  - 이벤트: `request.received`, `tool.started` / `tool.finished`, `process.started` / `process.finished`.
  - 필드: 도구 이름, `durationMs`, `outcome`, `exitCode`, `timedOut`, `mcpSessionFingerprint`, 최대 8개의 `activities`
    (바뀐 파일, Git, 빌드·테스트 요약).
  - 명령 문자열, 인자, 파일 내용, stdout/stderr 는 일부러 남기지 않는다.
- **관찰 지점이 있다.** stdio 서버의 transport 사슬에 "요청과 결과를 바꾸지 않는 관찰자" 가 이미 있다 (continuation 의
  호출 관찰). 같은 모양의 관찰자를 하나 더 끼울 수 있다. 별도 프록시 실행 파일은 필요 없다.
- **ChatGPT 대화 기록에는 도구 결과가 없다** (akra-tunnel 확인, 2026-11-21).
  - 남는 것: 인자. `recipient: "api_tool.call_tool"` 이고 `{"path":"/<appId>/...","args":{...}}` 형식이다.
  - 남지 않는 것: 결과 텍스트. 비어 있다.
  - 따라서 대화 기록에서 도구 이름, 인자, 호출 순서를 얻는다. 결과는 로컬에서만 얻는다.
- **모델·effort 선택은 미성숙하다.** launcher 에 이미지 모델 선택(119줄)만 있다. akra-tunnel-core `chat` 에는 없다.

### 4.8 참고 구현의 성숙도 (확인 2026-12-04)

| 영역 | akra-tunnel-core `chat` | [codex-chatgpt-web](https://github.com/miuuyy/codex-chatgpt-web) | [oracle](https://github.com/steipete/oracle) |
| --- | --- | --- | --- |
| 모델·effort 선택 | 없음 | `model-picker.ts` 405줄. selector 변형, 안내 문구 해석, 송신 전 확인 | `modelSelection.ts` 1,791줄 + `thinkingTime.ts` 1,629줄. 확인하지 못하면 보내지 않는다 |
| 송신 | `insertText`, 다시 읽어 비교, 버튼 하나일 때 1번 누름 | `execCommand("insertText")`, 전체 선택 후 교체, 정확한 다시 읽기, 실패하면 비움 | 작은 조각으로 붙여넣고 확인, 확인된 버튼을 1번만 누름, 다시 보내지 않음 |
| 턴 묶기 | marker 줄 | `data-turn-id` 기준선 + 단계(phase) | 대화 표지 + 턴 번호 |
| 완료 판정 | en/ko 레이블 | copy 버튼 있음 + Stop 없음 + 2초 안정 | 완료 안내 + copy-turn Markdown |
| Chat/Work 탭 | 없음 | 해당 없음 | `ensureChatMode` |
| 경고·제한 | §4.5 | rate-limit 대화창, 세션 만료, Cloudflare(`cf-mitigated`), 413 | `uiWarnings`, `chatgptThrottle` |
| 대화 기록 | 없음 (`cloud_chats.rs` 는 Akra Rust 쪽) | 없음 | `chatgptConversation.ts`: `mapping` 을 `current_node` 에서 `parent` 로 따라간다. `text`, `multimodal_text`, `code`, `execution_output`, `reasoning_recap`, `thoughts` 를 읽는다 |
| 브라우저 접근 | Electron isolated world | Playwright `connectOverCDP` | CDP |

CDP 를 허용했으므로 두 프로젝트의 코드를 Akra 로 옮기기 쉬워진다. Playwright 와 CDP 의 명령은 `webContents.debugger`
의 `sendCommand` 로 옮긴다.

추가 참고: [chatgpt-use](https://github.com/leeguooooo/chatgpt-use) 의 측정에 따르면 `chatgpt.com` 전체 이동 1번이
backend 요청 45개이다. ChatGPT 는 메시지 수가 아니라 요청 수로 제한한다. 이 프로젝트는 제한에 걸리면 계정 전체에
cooldown 을 둔다 (5분 → 15분 → 30분).

**라이선스:** codex-chatgpt-web 과 oracle 은 MIT 이다. 코드를 가져오면 저작권 고지와 허가 문구를 남긴다. 가져온 코드는
akra-tunnel-core (MIT 공개 저장소) 에 둔다.

## 5. 구조

```text
Desktop (원격 host 쓰기 허용 + 미확인 요청 카드 표시)
  │  Codex v2 JSON-RPC (thread/*, turn/*, item/*)
Gateway
  ├─ host local   → codex app-server (지금 그대로)
  │                 └─ local 연결의 위임 driver (reverse RPC) ─┐
  └─ host chatgpt → ChatGPT shim (PoC, 기본 꺼짐)       ← 제거 단위
        ├─ 페이지: local 연결의 driver 를 빌려 쓴다 ◀──────────┘
        │     조작 = 페이지 안 JS + CDP (webContents.debugger)
        ├─ 기록: bearer 로 /backend-api/conversation/<id> (cloud_chats 확장)
        ├─ 도구: 완료된 대화 기록의 호출 요청만 표시 (C2)
        │        Tunnel 관찰 채널(D1)은 로컬 참고용, shim 연결은 후속
        └─ 저장: shim 전용 thread/turn/item 저장소 (JSONL)
```

### 5.1 구성 요소

| 요소 | 책임 | 저장소 |
| --- | --- | --- |
| shim host | app-server v2 의 일부를 말한다. thread 저장, 턴 상태 기계, 항목 생성 | akra-desktop (Gateway upstream host) |
| 페이지 driver | ChatGPT 페이지 조작: 송신, 관찰, 중지, 모델 선택, connector 선택. shim 은 자기 host 연결이 아니라 local 연결의 driver 를 쓴다 | akra-tunnel-core `chat` + Desktop |
| 대화 기록 reader | 완료 기록의 답 원문, 공개 reasoning 요약, 도구 호출 요청을 얻는다 | akra-desktop (`cloud_chats.rs` 확장) |
| 도구 이벤트 원천 (후속 연동) | 일반 감사 로그와 D1 참고 채널은 분리한다. 현재 shim 은 이를 읽거나 결합하지 않는다 | akra-tunnel |
| shim 저장소 | thread/turn/item 원본 | shim 전용 폴더 |

### 5.2 턴 하나의 흐름

1. Desktop 이 `turn/start` 를 보낸다. thread id 는 shim 이 만든 값이다.
2. shim 은 `userMessage` 항목을 저장하고 `turn/started` 를 알린다.
3. shim 은 driver 에 송신을 요청한다. 입력: 새 대화 또는 이어 쓰기, connector, 모델, effort.
4. driver 는 송신을 확인하고 delivery 를 보고한다. 확인하지 못하면 다시 보내지 않는다.
5. 현재 shim 은 실시간 도구 이벤트를 연결하지 않는다. 독립 검증된 연동은 후속 조건(§6.1)이며, 지문이나 시간·순서의
   추정만으로 호출 시작·종료를 생성하지 않는다.
6. driver 가 페이지에서 완료를 감지한다 (B4).
7. reader 가 대화 기록을 1번 읽는다. 기록 조회는 계정 단위 429 제한이 있으므로 주기적으로 읽지 않는다. 정확한 완료
   턴과 marker 를 확인하면, 사용자에게 공개된 `reasoning_recap` 요약만 `reasoning` 으로 저장한다. 숨겨진 메시지와 원문
   생각은 제외한다. 호출 요청은 `mcpToolCall` 로 저장하되 실행 미확인 상태를 유지하고, 답 원문(Markdown)을
   `agentMessage` 로 저장한 뒤 `turn/completed` 를 알린다. 기록을 읽지 못하면 DOM 의 답을 쓰고 그 사실을 항목에
   남긴다. 이 경우 도구 항목이나 reasoning 을 추정하여 복원하지 않는다.
8. 실패, 중지, 제한은 `turn/completed` 의 실패 또는 중단 상태와 오류 글로 알린다.

### 5.3 지원하는 메서드

Desktop 이 원격 host 에 보내는 메서드는 cloud host 의 `ALLOWED_CLIENT_METHODS` 와 같다고 본다.

| 메서드 | 처리 |
| --- | --- |
| `initialize`, `initialized` | 최소 기능으로 답한다 |
| `model/list` | ChatGPT 의 모델과 effort 단계를 답한다 (B6 이 고를 수 있는 것만) |
| `thread/list`, `thread/read`, `thread/turns/list`, `thread/items/list` | shim 저장소에서 답한다 |
| `thread/resume`, `thread/unsubscribe` | shim 저장소와 구독 표 |
| `thread/start` | 새 thread 를 만든다. ChatGPT 대화는 첫 턴에 생긴다. Desktop 은 지금 원격 host 로 이것을 보내지 않는다 (A2) |
| `turn/start` | §5.2 |
| `turn/interrupt`, `thread/stop` | driver 의 중지 |
| 도구 승인 (server request 와 응답) | C3 부터. ChatGPT 의 도구 승인 카드를 server request 로 보낸다. 허용은 "Allow once", 거부는 "Deny" 로 페이지에 누른다. "Always allow" 와 세션 단위 허용은 쓰지 않는다 (Q-37-7). C3 전에는 거절한다 |
| `turn/steer`, `thread/compact/start`, `thread/fork` | JSON-RPC 오류로 답한다 |

쓰기 허용의 단계 (A2, C3):

- A2 는 PoC host 에 제한된 쓰기만 허용한다: `thread/start`, `turn/start`, `turn/interrupt`, `thread/stop`.
- A2 에서 승인 응답은 기본으로 거절한다. host 의 쓰기 허용만으로 승인 응답이 열리지 않는다.
- C3 는 PoC host 에만 별도의 승인 capability 를 켠다.
- Dots 클라우드와 다른 원격 host 는 바뀌지 않는다.
- 이 승인 카드는 ChatGPT 페이지의 카드를 대신 누른다. Akra 자체의 sandbox 나 권한 승인이 아니다.

승인 선택의 묶기 (B9, C3):

- 선택은 host, thread, turn, server request, 카드, 현재 계정에 묶는다.
- 누르기 바로 전에 카드가 그대로 있고 아직 유효한지 다시 확인한다.
- 중복 응답과 낡은 응답은 거절한다. 예: 여러 창의 같은 응답, 취소나 시간 초과 뒤의 응답, 카드 교체나 재연결 전의 응답.
- 누른 뒤 결과를 확인하지 못하면 다시 누르지 않는다. 상태를 알린다.
- 사용자가 ChatGPT 에서 "Allow all actions" 를 켜면 막지 않는다. Akra 는 이 설정을 바꾸지 않는다. 이 설정은 Akra 에 쓰기
  권한을 주지 않는다.

### 5.4 항목 대응

| ThreadItem | 원천 | 단계 |
| --- | --- | --- |
| `userMessage` | shim 이 받은 입력 | A1 |
| `agentMessage` | 대화 기록의 답 원문 (Markdown). 예비: DOM 의 답 | B1, B4 |
| `mcpToolCall` (이름, 인자) | 대화 기록 (`api_tool.call_tool`) | C2 |
| `mcpToolCall` (상태, 시간, exitCode, 바뀐 파일) | 감사 로그 — 검증된 묶기 전에는 미확인 | C2 (미완료) |
| `mcpToolCall` (제한된 결과 메타데이터, 후속) | 별도 관찰 채널 — Tunnel 의 참고 데이터만 구현, 원문 결과 수집 없음, Desktop 연동 보류 | D1 (부분 구현) |
| `reasoning` | 사용자에게 공개된 `reasoning_recap` 요약만. 숨겨진 메시지와 원문 생각은 제외 | D2 (#3241 merge) |
| 명령·파일 변경 카드 | 구성한 Tunnel connector 의 app ID 와 일치하는 요청만 shim 이 표시 유형을 정한다. 출처가 불명확한 기존 항목과 다른 connector 는 일반 도구로 표시한다. 실제 실행·변경의 증거는 만들지 않는다 | D2 (#3216, 2026-12-07 요청) |
| `agentMessage` delta | CDP 로 페이지가 받는 응답 흐름을 읽는다 (선택) | D2 |

## 6. 도구 호출 묶기

아래 표는 목표 계약과 현재 신뢰 수준을 구분한다. C2 (#3242 merge) 에서는 정확히 표시된 완료 턴의 호출 요청만
보인다. 시간·이름·순서만으로 다른 대화의 감사 로그를 결합하는 구현은 리뷰에서 제거했다. 실시간 상태와 결과는
독립적으로 검증된 묶기 전까지 표시하지 않는다.

| 층 | 방법 | 정확도 |
| --- | --- | --- |
| 도구 호출 ↔ ChatGPT 대화 | `openai/session` 지문 | 해당 로컬 호출을 구분하는 참고 값. 대화·계정의 독립적인 인증 증거는 아니다 |
| ChatGPT 대화 ↔ Akra thread | C2: 대화 기록의 이름·순서·인자는 요청 증거만 된다. D1: 예상 세션과 일회용 permit 이 맞는 경우에만 로컬 관찰 채널에 참고 관계를 기록한다 | 현재 정확한 대화·계정 ↔ thread 검증은 미완료. 첫 턴 자동 묶기도 미완료 |
| 턴 | 표시된 완료 턴의 대화 기록을 사용한다. 관찰 채널의 턴 단위 연결은 후속 계약이다 | 기록으로 호출 요청만 확인. 실행 여부 미확인 |

C2 의 한계:

- 대화 기록은 턴이 끝난 뒤에 1번 읽는다 (§5.2). 호출 요청은 턴이 끝날 때 한꺼번에 보인다. 실시간 묶기는 아직 없다.
- Desktop의 요청 카드에서 `요청 인자 보기`를 누르면 해당 기록의 인자를 JSON으로 읽을 수 있다.
  카드나 인자 영역을 닫으면 값이 숨겨진다. 실행 상태는 계속 미확인으로 표시한다.
- 같은 시간에 같은 connector 로 같은 도구를 부른 다른 대화와 잘못 결합할 수 있다. 이름·순서·시간만으로는 묶지 않는다.

### 6.1 D1 Tunnel 구현 상태 (2026-12-06 Asia/Seoul)

- 비공개 akra-tunnel PR [#106](https://github.com/akra-devs/akra-tunnel/pull/106) 이 master 에 merge 되었다.
  merge SHA: `9491bc069fc1d256a96b171ff5de42d103b13447`. 리뷰 대응 후 전체 시험 627건 통과, 19건 skip,
  격리 Windows runtime smoke 와 GitHub verify 통과. 운영 활성화나 실제 계정 검증은 하지 않았다.
- Q-37-4 후속 결정: 채널은 별도이며 기본 꺼짐이다. 허용된 제한된 구조 값만 기록하고 원문 인자·출력·파일 내용·비밀은
  기록하지 않는다. 요청 접수와 실행은 구별하며 용량 한도·종료·누락을 성공으로 해석하지 않는다. 세부 보존·삭제
  계약은 비공개 저장소의 PR 과 문서에 둔다.
- `akra_bind` 는 예상 세션을 확인하는 일회용 permit 이 필요하다. 처음부터 세션을 알 수 없는 경우에는 묶지 않는다.
  동일 OS 사용자 권한에서 작성된 receipt 는 `localAdvisory` 이며 독립적인 발급자·계정·실행 증거가 아니다.
- 독립적인 발급자와 세션·계정 검증 경계, 첫 턴 연결, Desktop reader, 실제 도구 턴 확인은 남아 있다.
  그 전에는 D1 을 운영에서 켜지 않으며, C2 의 실행 미확인 상태를 승격하거나 Akra 승인으로 간주하지 않는다.
  #3215 및 #3214 의 전체 완료 조건도 아직 충족하지 않았다.

### 6.2 D1 결정 (가): 참고용 결과 표시 (2026-12-07, 사용자 결정)

- 도구 실행 결과는 "참고용"으로만 보인다. 독립 발급자와 세션 인증 설계 (나) 는 하지 않는다. 이 기능은 임시 PoC 이고,
  결과는 표시만 하며 승인이나 다음 동작의 근거가 되지 않는다.
- 첫 턴 연결: Tunnel permit 의 `sessionBinding: "presenter"` (akra-tunnel #107). 일회용 token 을 낸 세션을 묶는다.
  token 은 Akra 가 자기 thread 의 메시지에만 넣는다. 5분 안에 다른 대화로 옮겨지면 그 대화가 묶일 수 있어서,
  기록은 계속 `localAdvisory` 이다.
- 켜기: Tunnel audit root 의 빈 파일 `observation-v1.enabled` (또는 `AKRA_CHAT_OBSERVATION=1`) 로 runtime 을
  켜고, shim 의 `tools.json` 에 `observationDirectory` 를 적는다. 둘 중 하나라도 없으면 지금과 같다.
- shim: 아직 receipt 가 없는 thread 의 송신에 permit 을 쓰고 메시지 끝에 `akra_bind` 호출 요청 한 줄을 붙인다.
  턴이 끝나면 receipt 의 `tool.response` 를 도구 요청과 이름·순서가 1:1 로 같을 때만 `akraObservation` 으로 붙인다.
  조금이라도 어긋나면 하나도 붙이지 않는다. 요청은 계속 `chatgptExecutionUnverified` 이다.
- Desktop: 카드에 "참고: 성공/실패…" 와 시간을 보이고, 펼치면 "Tunnel 기록 (참고용, 검증 안 됨)" 을 보인다.

## 7. 브라우저 조작 강화 (차용)

| 조각 | 내용 | 가져올 곳 |
| --- | --- | --- |
| B0 | 위임 보기에 `webContents.debugger` 를 붙이고 떼는 수명 관리, `CdpPort` 구현. `cloud_chats.rs` 에 원본 기록 읽기 추가 | akra-tunnel-core `CdpPort` (D7), oracle `chatgptConversation.ts` |
| B2 | 숨김 view 를 화면 밖에 두고 CDP device emulation 으로 크기를 강제한다. 크기가 320×240 이상일 때만 일한다. CDP focus emulation 을 켠다. 구조 진단(내용 없음)을 남긴다 | 29-ref 의 H1, H2, 진단 항목, oracle `focusEmulation.ts` |
| B3 | 송신: 페이지 안 `execCommand("insertText")` 로 넣고 다시 읽어 정확히 비교하고, 다르면 비운다. 확인된 버튼을 CDP 입력으로 1번만 누른다. 다시 보내지 않는다 | 29-ref 의 I1, oracle |
| B4 | 완료 감지(copy 버튼, Stop 없음, 안정 시간), 오류·제한 감지, 계정 cooldown, 페이지 이동 줄이기 | codex-chatgpt-web, oracle, chatgpt-use |
| B5 | 새 대화를 Chat 탭에서 시작한다. 이어 쓰는 대화가 Work 탭이면 거부한다 | oracle `ensureChatMode` |
| B6 | 모델과 effort 를 CDP 입력으로 고르고 다시 읽어 확인한다. 확인하지 못하면 보내지 않는다 | oracle `modelSelection.ts`, `thinkingTime.ts`, codex-chatgpt-web `model-picker.ts` |
| C1 | connector 선택: akra-tunnel-core `legacy` 의 `@` 입력, plugin 선택, chip 확인 코드를 `chat` 경로에 잇는다 | akra-tunnel-core `legacy/continuation-input.mjs` |
| B8 (2026-12-04 추가) | Work 넘기기 카드 감지. 안전하게 식별한 현재 카드에 "Chat에 머무르기" 를 최대 1번 누른다. "Work에서 계속하기" 는 누르지 않는다. 카드 없는 멈춤을 알린다 (Q-37-8, #3217) | 공개 보고 (openai/codex 이슈). 참고 구현에는 없다 |
| B9 (2026-12-04 추가) | 도구 승인 카드 감지, 관찰 보고, `allow_once`·`deny` 선택 API (Q-37-7, §5.3, #3218) | codex-chatgpt-web `tool-approval-dom.test.ts` |

C3 (도구 승인을 thread 의 승인 카드로) 는 브라우저 강화가 아니다. shim 과 Desktop 의 조각이다 (§5.3, §10).

### 7.1 제약

- **CDP 는 `webContents.debugger` 로만 쓴다.**
  - 붙이는 대상은 위임 보기 하나이다. 보기를 닫으면 뗀다.
  - remote-debugging port 는 열지 않는다. `delegatedChatEnvironmentAllowed` 의 거절은 그대로 둔다.
  - 필요한 domain 만 켠다. `Runtime.enable` 같은 명령은 페이지가 탐지할 수 있다 (§12).
  - 텍스트 입력에는 CDP `Input.insertText` 를 쓰지 않는다. ChatGPT 의 Lexical 이 이것을 실제 타이핑으로 보고 Markdown
    단축키를 적용한다 (codex-chatgpt-web 의 관찰). 텍스트는 페이지 안 `execCommand("insertText")` 로 넣고, 클릭과 키는
    CDP `Input` 으로 보낸다.
- **bearer 는 대화 기록을 읽는 데만 쓴다.**
  - 첫 경로는 `cloud_chats.rs` 이다. 토큰은 Rust 쪽의 curl stdin 에만 있다. 페이지나 Desktop renderer 로 가지 않는다.
  - 계정이 다르거나 이 경로가 막히면, 둘째 경로로 페이지 안에서 `/api/auth/session` 의 토큰으로 읽는다 (oracle 의 방식).
    이때 토큰은 페이지 밖으로 내보내지 않는다.
  - 쓰기 요청은 보내지 않는다. 기록 조회의 계정 단위 429 를 지킨다 (§5.2).
- **모델 이름의 글자에 기대지 않는다.** chatgpt-use 는 picker 문구가 3주에 3번 바뀌었다고 보고한다. 구조 속성과 위치로
  고르고, 고른 뒤 다시 읽어 확인한다.
- **각 조각은 fixture 와 회귀 시험을 함께 넣는다.** 페이지 조각은 DOM fixture, 기록 reader 는 기록 JSON fixture 를 쓴다.
- **강화는 위임에도 쓴다.** B0, B2–B6, B8, B9, C1 은 plan 29 위임에도 이롭다. 제거 대상이 아니다.

### 7.2 이미지 첨부 (2026-12-07 구현)

사용자 요청: "oracle 과 codex-chatgpt-web 를 확인하고 더 세련되고 안정된 방법으로 이미지 첨부까지 구현해" (2026-12-07).

참고 구현의 선택:

- codex-chatgpt-web (`7e18e52`) 는 ChatGPT 자신의 업로드 처리 응답을 본다. `process_upload_stream` 이
  `file.processing.completed` 를 보내면 그 파일이 끝난 것이다. 서버 쪽 완료 신호이므로 이것을 옮겼다.
- oracle (`2f04f44`) 은 DOM 휴리스틱이 많다 (`attachments.ts` 약 2,270줄). 옮기지 않았다.

흐름:

1. Desktop renderer 는 이미지를 `{type: "image", url: "data:image/...;base64,..."}` 입력으로 보낸다 (#2838 의 입력창 첨부).
2. shim (`host.rs`) 은 텍스트를 요구한다. png, jpeg, webp, gif 의 base64 `data:` URL 만 받는다. 최대 10장, 장당 20 MiB,
   합계 50 MiB 이다. 다른 입력은 버리지 않고 거절한다. 다시 시작한 뒤 관찰만 하는 턴은 이미지를 다시 보내지 않는다.
3. driver 요청 `submit` 의 `attachments: [{mimeType, data}]` 로 Desktop 에 넘긴다.
4. Desktop 은 같은 한도와 파일 서명(magic bytes)을 다시 확인한다. 새 임시 폴더에 `akra-image-<순서>-<sha256 12자>.<확장자>`
   로 쓴다. 이름은 내용과 순서로만 정해지므로 같은 요청은 같은 fingerprint 를 갖는다.
5. akra-tunnel-core `chat` (#38) 은 connector 선택 뒤, 텍스트 전에 파일을 올린다.
   - composer form 의 사진 input (또는 하나뿐인 일반 다중 파일 input) 에 표시를 붙이고 CDP `DOM.setFileInputFiles` 로 넣는다.
   - 파일마다 처리 완료 응답과 미리보기가 보이고 진행 표시가 없어야 보낸다.
   - 429 는 `upload_limited`, 다른 실패는 `attachment_failed`, input 이 없으면 `attachment_unavailable`, 120초 안에 확인하지
     못하면 `attachment_unconfirmed` 이다. 모두 `not_sent` 이고 이 job 의 미리보기를 지운다.
   - 이 job 의 파일이 아닌 미리보기가 있으면 보내지 않는다.
6. 보내기가 끝나면 Desktop 은 임시 폴더를 지우고 업로드 허용을 거둔다.

CDP 범위 (§7.1 의 예외):

- 위임 보기의 CDP 허용 목록에 `DOM.getDocument`, `DOM.querySelector`, `DOM.setFileInputFiles`, `Network.enable`,
  `Network.getResponseBody`, `Network.streamResourceContent` 만 더했다. 두 domain 의 다른 명령은 그대로 막는다.
- `DOM.setFileInputFiles` 는 ChatGPT 페이지에서만, Desktop 이 지금 보내는 요청을 위해 쓴 파일에만 허용한다. 다른 로컬
  파일은 올릴 수 없다.

실제 계정 확인 (2026-12-07): 이미지 1장 (`left=red, right=blue`) 과 2장 (`count=2`) 이 각각 약 18초에 끝났다. 임시 폴더는
남지 않았다.

## 8. 표시와 안전

- PoC thread 는 출처를 보인다. 예: host 이름 "chatgpt" 와 thread 메타데이터. 사이드바에는 이미 `akra/chats` 의 "ChatGPT"
  칸이 있으므로 이름이 겹치지 않게 한다.
- ChatGPT 가 호출한 tunnel 도구는 실행되는 경우 Akra 의 승인·sandbox 밖에서 실행될 수 있다. 요청 카드의 존재가 실행을
  증명하지 않는다. D2 에서도 성공·실패·실행 시간이나 적용된 diff 를 추정하지 않고 ‘실행 미확인’ 을 유지한다.
- A2 는 PoC host 에 제한된 쓰기만 허용한다. 승인 응답은 C3 의 별도 capability 로만 연다 (§5.3). PoC host 의 승인 카드는
  ChatGPT 의 카드를 대신 누른다는 것을 보인다. Akra 자체의 권한 승인처럼 보이면 안 된다.
- 기본은 꺼짐이다. 켜는 방법은 Gateway 쪽 설정(시작 때 읽음)과 Desktop 쪽 보기 설정 두 가지이다. Dots 클라우드의
  `remoteAgents` 와 분리한다 (A2).
- bearer 와 CDP 의 사용은 위 §7.1 의 범위를 넘지 않는다.
- 실제 계정 쓰기(메시지 보내기)는 매번 사용자 허락 뒤에 한다 (D-19 의 경계, `17-akra-desktop/03-decisions.md`).

## 9. 제거 계약

| 항목 | 규칙 |
| --- | --- |
| 켜기 | Gateway 설정 하나 (시작 때 읽음) + Desktop 보기 설정 하나. 둘 다 기본 꺼짐 |
| 코드 | shim 모듈 하나. 조립(composition)의 host 등록 한 곳만 shim 을 import 한다 |
| Desktop | 원격 host 쓰기 허용(A2). 다른 원격 host 에도 쓸 수 있는 일반 기능이면 남기고, PoC 전용이면 지운다 |
| 저장 | shim 전용 폴더 하나 |
| 경계 | `tests/architecture_boundaries.rs` 로 Rust 쪽을 검사한다: 조립 밖의 코드는 shim 을 import 하지 않는다. Desktop 과 akra-tunnel-core 쪽은 이 시험이 보지 않는다. 리뷰로 지킨다 |
| akra-tunnel | 관찰 채널(D1)은 기본 꺼짐. 운영 중 잠금을 임의 해제하지 않는다. 런타임을 중지하고 채널만 제거하며, 보존·만료·잔여 파일 삭제는 비공개 D1 #106 의 계약에 따른다 (§6.1). 일반 감사 로그는 보존한다 |
| 남기는 것 | 브라우저 강화(B0, B2–B6, B8, B9, C1)는 위임에도 쓰므로 남긴다 |

### 제거 절차

1. Gateway의 `AKRA_CHATGPT_SHIM` 설정과 `$AKRA_HOME/chatgpt-shim/enabled` 플래그를 해제한다.
   Desktop의 `akra.remoteWriteHosts`에서는 `chatgpt-poc` 항목만 제거한다.
2. `src/composition/production.rs`에서 `chatgpt_shim::build_host` 호출을 지운다.
   `src/composition/chatgpt_shim.rs`와 `src/composition/mod.rs`의 모듈 선언을 지운다.
3. `src/adapter/outbound/chatgpt_shim.rs`와 그 하위 모듈을 지운다.
   `src/adapter/outbound/mod.rs`의 모듈 선언도 지운다.
4. Desktop에서 `CHATGPT_POC_HOST` 전용 composer·승인 분기, shim 요청 카드 처리,
   `chatgptToolHosts.ts`의 설정 요약과 연결된 IPC·화면을 제거한다. 일반 원격 호스트 쓰기,
   ChatGPT 기록 읽기와 plan 29 위임 경로를 유지한다.
5. `$AKRA_HOME/chatgpt-shim`의 저장 파일은 위 표의 보존 기준에 따라 처리한다.
   Tunnel 관찰 채널에는 §6.1의 보존·만료 규칙을 적용한다.

2026-12-10에 `main@7f851fc69ccb648bce2cf428d454e398328d808a`의 등록 위치와 사용처를 대조했다.
Linux x64 WSL에서 동일 커밋의 `src`와 경계 시험 소스를 추출했다.
저장소 lockfile의 parser 의존성 버전을 사용해
`only_composition_imports_the_chatgpt_shim_host`를 실행했다. Rust 1.97.0에서 1건이 8.45초에 통과했다.
이 결과는 Rust import 경계에 적용된다. 제거 후 전체 빌드는 후속 제거 작업의 검증으로 남긴다.

예상 0.5–1 작업일.

## 10. 조각과 견적

가정: 1인 + AI 에이전트가 작업한다. 시험, 리뷰, CI 를 포함한다. 실제 계정 확인의 대기 시간은 뺀다. 숫자는 코드 크기
비교와 이 저장소의 PR 단위로 정한 추정이다.

| 조각 | 내용 | 저장소 | 작업일 | PR |
| --- | --- | --- | --- | --- |
| A0 | 남은 결정 확정 (Q-37-1 – Q-37-4, Q-37-6 – Q-37-8) | akra-desktop | 0.5–1 | 1 |
| A1 | shim 골격, 가짜 항목, JSONL 저장소, host 등록과 설정, Codex v2 스키마 적합성 시험 | akra-desktop | 3–5 | 1–2 |
| A2 | Desktop: host 별 쓰기 허용, 원격 보기의 composer 와 새 thread, Dots 와 분리된 켜기, e2e | akra-desktop | 2–3 | 1 |
| B0 | `webContents.debugger` 수명 관리, `CdpPort`, `cloud_chats.rs` 의 원본 기록 읽기, 기록 JSON fixture | core + akra-desktop | 2–3 | 1 |
| B1 | `turn/start` 를 local 연결의 driver 에 연결, 이어 쓰기, 실패를 `turn/completed` 로 | akra-desktop | 2–3 | 1 |
| B2 | 숨김 view 표시(CDP emulation)와 구조 진단 | core + akra-desktop | 1–2 | 1 |
| B3 | 송신 강화 | core | 2–3 | 1 |
| B4 | 완료 감지, 오류·제한, cooldown, 페이지 이동 줄이기 | core | 2–3 | 1–2 |
| B5 | Chat 탭 보장 | core | 0.5–1 | B4 와 함께 |
| B6 | 모델·effort 선택과 확인 (CDP 입력), `model/list` 대응 | core + akra-desktop | 3–5 | 1–2 |
| B7 | DOM fixture 와 회귀 시험 | core | 2–3 | 각 PR 안에 |
| C1 | connector 선택: `legacy` 코드를 `chat` 경로에 잇기 | core | 1–2 | 1 |
| C2 | 대화 기록 → `mcpToolCall` 요청 표시 merge (#3242), 검증된 감사 로그 연결은 미완료 | akra-desktop | 2–3 | 1 |
| D1 | 관찰 채널 + `akra_bind` (Tunnel 참고 채널 merge, Desktop 연동 보류: §6.1) | akra-tunnel + akra-desktop | 3–5 | 2 |
| D2 | 미확인 명령·파일 변경 카드의 표시 분류, 공개 reasoning 요약 (#3241 merge), delta(CDP, 선택) | akra-desktop + core | 2–4 | 1–2 |
| B8 (2026-12-04 추가) | Work 넘기기 카드: Chat 에 머무르기, 카드 없는 멈춤 알림. 선행: B0 | core | 1–2 | 1 |
| B9 (2026-12-04 추가) | 도구 승인 카드: 감지와 선택 API. 선행: B0 | core + akra-desktop | 2–3 | 1 |
| C3 (2026-12-04 추가) | 도구 승인을 thread 의 승인 카드로, 승인 capability. 선행: 게이트 2, B1, A2, B9 | akra-desktop | 2–3 | 1 |

"core" 는 akra-tunnel-core 이다. akra-desktop 은 고정한 commit SHA 를 올려서 반영한다 (D7).

| 등급 | 범위 | 누계 작업일 | 목표 (현재 완료 여부와 구분) |
| --- | --- | --- | --- |
| A | A0–A2 | 5.5–9 | 화면 경로 증명 (가짜 항목, 쓰기 가능한 원격 host). 계정이 필요 없다 |
| B | + B0–B7 | 20–32 | 텍스트 대화 PoC |
| C | + C1–C2 | 23–37 | 호출 요청과 검증된 실행 상태가 보이는 PoC. 현재 요청 표시만 구현 |
| D | + D1–D2 | 28–46 | 공개 reasoning 요약과 종류별 요청 카드, 독립 검증 후 연결할 제한된 결과 메타데이터. 현재 Tunnel 참고 채널만 merge 됐으며 결과 표시와 Desktop 연동은 미완료 |

B8, B9, C3 는 2026-12-04 에 더했다. 합 5–8일 (추정) 은 위 누계에 없다. B8, B9 는 B 등급, C3 는 C 등급에 든다.
더하면 누계는 B 23–37, C 28–45, D 33–54 이다. B 와 C 의 완료에는 이 조각들이 필요하다.

지속 비용 (추정):

- ChatGPT DOM 변경 대응: 월 1–3일.
- Codex 스키마 갱신: 갱신마다 0.5일.
- 제거: 0.5–1일 (§9).

## 11. 게이트와 중단 기준

| 게이트 | 시점 | 기준 |
| --- | --- | --- |
| 게이트 0 | A 뒤 | Desktop 이 가짜 항목을 일반 thread 처럼 그리고, 원격 host 에서 composer 로 `turn/start` 를 보낸다 (e2e) |
| 게이트 1 | B 전 | 계정의 한도 통합 상태를 `Settings → Usage` 에서 확인한다. Thinking 이 공유 한도를 쓰면, B 이후는 "ChatGPT 전용 모델이나 기능이 필요한가" 로만 정한다 |
| 게이트 2 | C 전 | 실측 20턴에서 성공 18턴 이상, 중복 송신 0, 끊김 뒤 회수 1번 이상 확인. B8 도 확인한다: Work 넘기기 카드가 나온 턴, "Chat에 머무르기" 누름 (카드마다 0–1번), "Work에서 계속하기" 누름 0번, 카드 없는 멈춤. 통과하면 C2 를 시작하고 D1 을 다시 평가한다. D1 은 통과만으로 시작하지 않는다 (Q-37-4) |

- 게이트 0 결과 (2026-12-05): 통과. 이 브랜치의 `akra-gateway` 를 shim 을 켜고 띄웠고 로컬 host 는 가짜 codex 이다. Desktop 의 새 대화와 composer `turn/start` 가 가짜 항목을 그리고, 다시 불러와도 남는다. 시험: `desktop/test/e2e/chatgpt-shim-gate0.mjs` (수동, Windows, A1 보존용). B1 이후에는 고정 답이 사라지므로 A1 바이너리와 `AKRA_GATE0_A1=1` 로만 재현한다. B1의 회귀는 driver fixture 시험에서 검증한다.
- 게이트 1 결과 (2026-12-10): 로그인된 웹 계정에서 `설정 → 사용량`의 `플랜 사용 한도`를 확인했다. 화면은 Codex, Work, 워크스페이스 에이전트, Excel용 ChatGPT가 한도를 공유한다고 표시했다. Chat 대화는 그 공유 범위에서 제외됐다. 이 결과는 그날 조회한 계정 화면에 적용한다. 조회만 수행했다. [사용량 설정](https://chatgpt.com/settings/usage)
- 게이트 2 준비 (2026-12-05): 실측 실행기 `desktop/scripts/chatgpt-g2-runner.mjs` 와 기록 양식 [`docs/validation/plan37-g2-real-turns.md`](../validation/plan37-g2-real-turns.md). 실제 20턴은 B1 (#3236) merge 와 사용자 허락 뒤에 돌린다. 결과는 그 양식으로 여기에 적는다.
- 게이트 2 결과 (2026-12-06): 자동 기준 통과. 20턴 중 19턴 성공, 중복 송신 0, 끊김 뒤 회수 1, 승인 카드 누름 0. 계정 경고는 운영자가 확인한 뒤 최종 판정한다. 기록: [`plan37-g2-real-turns.md`](../validation/plan37-g2-real-turns.md#결과).
- Desktop 후속 입력 (2026-12-10): `remote-host-write.mjs`는 실제 Desktop 입력창으로 가짜 Gateway의 같은 PoC 스레드에
  메시지 두 개를 보낸다. 각 메시지의 호스트, 스레드 ID와 송신 1회를 검사한다. 스레드를 다시 열어 두 완료 턴이
  순서대로 한 번씩 보이는지 확인한다.
- Desktop 실제 계정 다중 턴 (2026-12-10, [#3201](https://github.com/RefinedStone/akra-desktop/issues/3201)). Windows 11 빌드 26300에서
  Desktop `7037189bb`와 [#3365](https://github.com/RefinedStone/akra-desktop/pull/3365)의 기존 Windows Gateway 바이너리로 검증했다.
  `chatgpt-poc`의 도구 없는 새 스레드 하나에서 Desktop 입력창으로 두 턴을 보냈다. 두 응답이 화면에 표시됐고, 두 번째 응답은
  첫 번째 메시지의 확인 단어를 돌려줬다. 격리 Gateway 기록에는 같은 스레드와 ChatGPT 대화에 연결된 완료 턴 두 개가 남았다.
  각 턴에는 사용자 항목과 응답 항목이 한 번씩 있었고, 완료까지 각각 14.9초와 9.0초가 걸렸다. 이 실행은 ChatGPT PoC 호스트를
  검증했다. Desktop은 로컬 Codex의 생성 타입 `0.171.0`과 실행 버전 `0.175.0`의 차이를 표시했다.
- C3 실측 (2026-12-08): 미완료. 실제 도구 턴에서 ChatGPT 가 승인 카드 없이 도구를 실행했다 (사용자의 connector 설정). 같은 턴은 대화 기록이 끝났는데도 core 관찰이 완료를 보지 못했다. 기록: [`plan37-c3-approval-real-turns.md`](../validation/plan37-c3-approval-real-turns.md).

중단 기준 (제안):

- 월 유지비가 3일을 넘는다.
- 성공률이 90% 아래이다.
- 계정 경고가 1번이라도 온다.

## 12. 위험

| 위험 | 영향 | 대응 |
| --- | --- | --- |
| 12월 한도 통합 | 비용 이점이 없어진다. Instant 만 남는다 | 게이트 1 |
| 약관 (자동 송신, Output 추출) | 계정 제재 가능성 (codex-chatgpt-web #119 보고). 기록을 bearer 로 읽으므로 "programmatically extract" 조항의 위험이 커진다 | 사용자가 위험을 알고 승인했다 (2026-12-04). bearer 는 읽기만 한다. 요청 수를 줄인다. 기본 꺼짐 |
| 기록 조회의 계정 단위 429 | 사이드바 "ChatGPT" 칸과 한도를 나눈다 | 턴이 끝날 때 1번만 읽는다. 429 면 DOM 의 답을 쓴다 |
| CDP 탐지 | 페이지나 Cloudflare 가 debugger 흔적을 보고 챌린지를 낼 수 있다 | 필요한 domain 만 켠다. 챌린지는 사람에게 넘긴다 (plan 29 원칙) |
| 이미지 첨부의 `DOM`·`Network` domain (§7.2) | 탐지 흔적이 늘 수 있다. 업로드가 로컬 파일을 내보내는 통로가 될 수 있다 | 이미지가 있는 턴에서만 켠다. 명령 6개만 허용한다. Desktop 이 그 요청을 위해 쓴 파일만 올린다 |
| bearer 유출 | 계정 탈취 | Rust curl stdin 경로를 먼저 쓴다. 페이지 경로의 토큰은 페이지 밖으로 내보내지 않는다. 로그와 진단에서 빠지는지 시험한다 |
| ChatGPT DOM 변경 | 자주 깨진다 | fixture, 확인 실패 시 중지, 구조 진단 |
| Pro 모델의 connector 제한 (미확인) | Pro 로는 도구 턴을 할 수 없다 | 도구 턴은 Thinking 모델로 한다 |
| 승인 없는 실행이 Codex thread 처럼 보임 | 사용자가 오해한다 | 출처 표시 (§8) |
| D1 의 관찰 기록과 신뢰 경계 | 잘못된 대화 묶기, 내용 노출 또는 실행 확인으로 오인 | 별도 참고 채널, 기본 꺼짐, 구조 값만 기록, 검증된 연동 전 상태 승격 금지 (§6.1, Q-37-4) |
| `openai/session` 의 변경 | 묶기가 깨진다 | 일치가 검증되지 않으면 미확인. C2 기록 요청 표시는 유지하고 추정 로그 결합을 하지 않는다 |
| Codex 스키마 갱신 | shim 이 깨진다 | 적합성 시험 (A1) |

## 13. 결정

결정의 근거:

- Q-37-5 는 사용자가 명시적으로 승인했다 (2026-12-04).
- 나머지 7개는 위임으로 권장안을 수용한 결정이다. 사용자는 A0 의 결정을 권장안으로 진행하도록 위임했다. 사용자는
  2026-12-04 에 리뷰 대응 뒤 이 결정의 PR(#3230) 머지를 지시했다. 사용자가 질문마다 명시적으로 답한 것은 아니다.
- 답이 바뀌면 이 표와 관련 조각을 고친다.
- 이 위임은 실제 계정 쓰기나 승인 선택을 허락하지 않는다. 실제 계정 송신은 그대로 매번 사용자 허락 뒤에 한다 (D-19).

| 번호 | 질문 | 결정 |
| --- | --- | --- |
| Q-37-1 | D-05 의 예외를 둘 것인가 | **결정 (2026-12-04, 위임으로 권장안 수용).** PoC host 에만 둔다. 다른 host 의 원본은 그대로 app-server 가 가진다. D-05 에 예외를 적었다. R7 은 이 예외에 들지 않는다. R7 은 따로 정한다 |
| Q-37-2 | plan 29 와의 관계 | **결정 (2026-12-04, 위임으로 권장안 수용).** 별도 plan 으로 둔다. plan 29 의 "중간 대화 없음", §16, Q-D2-2 기본값은 바꾸지 않는다 |
| Q-37-3 | host 의 위치 | **결정 (2026-12-04, 위임으로 권장안 수용): (가).** (가) 별도 원격 host + Desktop 의 host 별 쓰기 허용(A2). (나) local host 안에서 thread id 로 나누기: Desktop 은 그대로이지만 Gateway 가 `thread/list` 병합, 페이징, 알림 섞기를 해야 하고 D-11 의 "본문을 바꾸지 않는다" 와 부딪친다 |
| Q-37-4 | D1 의 내용 채널 | **결정 (2026-12-04, 위임으로 권장안 수용).** C2 로 시작한다. 게이트 2 뒤 재평가. **후속 결정 (2026-12-06, 리뷰 대응·머지 지시).** 기본 꺼짐인 로컬 참고 채널만 구현하여 Tunnel #106 merge (§6.1). 독립 발급자·세션·계정 검증 및 Desktop 연동 전에는 운영에서 켜지 않으며, 실행/승인 확인 증거로 쓰지 않는다 |
| Q-37-5 | 신뢰된 입력 방법과 대화 기록 읽기 | **결정 (2026-12-04, 사용자 승인).** CDP 는 `webContents.debugger` 로 쓰고, bearer 로 대화 기록을 읽는다. remote-debugging port 는 쓰지 않는다. Q-REF-1 도 같이 결정되었다 |
| Q-37-6 | 모델 범위 | **결정 (2026-12-04, 위임으로 권장안 수용).** Thinking 과 effort 단계만 고른다. Pro 는 도구 없는 턴에만 쓴다. **후속 결정 (2026-12-07, 사용자 지시).** PoC 입력창의 "다음 턴 설정" 에서 모델과 추론 수준(`low` Instant, `medium`, `high`, `xhigh`)을 고른다. 승인·sandbox 정책은 보이지 않는다. 기본 추론 수준은 `high` 이다. 이미 고른 대화는 그 값을 이어 쓴다 **후속 결정 (2026-12-13, 사용자 선택).** 페이지가 선택을 적용하지 못해 전송 전에 거절하면(`model_unavailable`, `model_unconfirmed`, 예: picker 가 없는 Free 요금제), 그 대화의 다음 턴은 picker 를 열지 않고 페이지 현재 모델(`chatgpt-page`)로 보낸다. 사용자가 모델을 직접 고르면 다시 그 모델을 쓴다. 완전 자동화 목표는 확정 미전송 단계를 페이지 현재 모델로 한 번 다시 보내고 "모델 대체" 를 기록한다. 수동 목표는 보류하고 `재개` 로 확인한 뒤 보낸다 |
| Q-37-7 | ChatGPT 도구 승인 카드 ("Allow ChatGPT to use <app>?") 의 처리 | **결정 (2026-12-04, 위임으로 권장안 수용): (가).** (가) Akra thread 의 승인 카드로 보이고, 사용자의 선택을 페이지에 누른다 (B9 #3218, C3 #3219). (나) 사용자가 ChatGPT 의 connector 설정을 "Allow all actions" 로 둔다. 카드가 나오지 않는다. 사용자가 ChatGPT 에서 고르는 설정이므로 막지 않는다. Akra 는 이 설정을 바꾸지 않고, 이 설정으로 쓰기 권한을 얻지 않는다. (다) "Allow once" 를 자동으로 누르는 설정. 두지 않는다. 선택의 묶기와 중복·낡은 응답의 거절은 §5.3 에 있다 |
| Q-37-8 | ChatGPT 가 Work 로 넘기기를 권하는 카드의 처리 | **결정 (2026-12-04, 위임으로 권장안 수용).** 안전하게 식별한 현재 카드에만 "Chat에 머무르기" 를 최대 1번 누른다 (B8 #3217). 카드 없이 멈춘 대화에는 자동 후속 송신 ("이 Chat 에서 계속") 을 하지 않는다. 멈춤을 알린다. G2 실측(#3213)에서 빈도를 보고 다시 정한다 |

## 14. 확인하지 않은 것

- shim 이 지원하지 않는 메서드에 오류로 답할 때 Desktop 화면.
- `openai/session` 의 공식 문서 원문. 한 대화 안에서 값이 늘 같은지.
- Pro 모델의 connector 제한의 공식 원문.
- ChatGPT 화면이 도구 호출을 그리는 DOM 모양.
- 대화 기록에서 "턴이 끝났다" 를 나타내는 필드의 정확한 이름과 뜻. chatgpt-use 는 `end_turn` 을 쓴다고 쓴다.
- 페이지 안 둘째 경로: Electron isolated world 의 `fetch` 가 페이지와 같은 쿠키와 origin 으로 나가는지. 안 되면 CDP
  `Runtime.evaluate` 로 main world 에서 읽는다.
- `webContents.debugger` 를 붙인 보기가 ChatGPT 나 Cloudflare 에서 다르게 다루어지는지.

## 15. 출처

- [Understanding ChatGPT and Codex usage limits (OpenAI Help Center 20001625)](https://help.openai.com/en/articles/20001625-understanding-chatgpt-and-codex-usage-limits)
- [Secure MCP Tunnel (OpenAI)](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels)
- [OpenAI Developer Community: Apps 와 Pro 모델](https://community.openai.com/t/openai-s-own-developer-mode-documentation-says-multiple-apps-can-be-combined-but-actual-custom-mcp-openai-apps-behavior-does-not-match/1383485)
- [miuuyy/codex-chatgpt-web](https://github.com/miuuyy/codex-chatgpt-web) ([조사 기록](29-ref-codex-chatgpt-web.md))
- [steipete/oracle](https://github.com/steipete/oracle) (commit `370a0a9`, 2026-11-20)
- [leeguooooo/chatgpt-use](https://github.com/leeguooooo/chatgpt-use)
