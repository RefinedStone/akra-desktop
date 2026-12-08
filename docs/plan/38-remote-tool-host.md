# 38. 원격 tool host: tunnel 을 다른 기계에 두고 쓰기

상태: **Proposed (설계 중)**. 현재 제품 동작을 설명하지 않는다. · 기준일: 2026-12-09 (Asia/Seoul) ·
기준 커밋: `9af057725` (`origin/dev`), akra-tunnel `6159073` (`master`) ·
관련: [plan 37 ChatGPT thread PoC](37-chatgpt-thread-mirror-poc.md),
[plan 29 위임 실행](29-akra-delegated-execution.md) (§8.2, §8.4, Q-DE16),
[D3 ChatGPT 채팅 백엔드](29-d3-chatgpt-chat-backend.md) (Q-D3-6),
[D7 akra-tunnel-core](29-d7-akra-tunnel-core.md) (D7-4, Q-D7-5), #3196, #3219

## 한 줄 요약

ChatGPT 의 도구 호출은 OpenAI cloud 를 거쳐 tunnel 로 간다. Akra 와 tunnel 은 직접 연결되지 않는다. 그래서 tunnel 은
어느 기계에 있어도 된다. 이 문서는 Akra 의 "tunnel 은 이 PC 에 있다" 가정을 걷어 낸다. ChatGPT thread 마다 도구를
실행할 기계 (tool host) 를 하나 고른다. Akra Desktop 은 tool host 를 운영하지 않는다.

## 1. 사용자가 원하는 것 (요청 2026-12-09)

- ChatGPT 는 `@tunnel-win` 같은 connector 로 tunnel 을 부른다. 그러므로 tunnel 서버는 외부에 있어도 된다.
- `tunnel-mac` 도 있다. 지금은 꺼 두었지만 켜면 접속할 수 있다.
- 외부 tunnel 을 쓰는 형태가 아키텍처적으로 문제가 없어야 한다. 레이어 위반이 없어야 한다.
- 지금은 Akra Desktop 이 tunnel 도 서빙하는 개념이다. 이것을 어떻게 나눌지 설계한다.

## 2. 범위

### 2.1 목표

1. ChatGPT PoC thread (plan 37 의 `chatgpt-poc` host) 가 tool host 를 고른다. 이 PC (`tunnel-win`) 와 다른 기계
   (`tunnel-mac`) 를 모두 쓸 수 있다.
2. 이 PC 에 tunnel 이 설치되지 않아도 ChatGPT 페이지 driver 가 돈다.
3. Akra Desktop 과 Akra Tunnel launcher 를 같은 PC 에서 함께 켤 수 있다.
4. 화면은 도구가 어느 기계에서 실행되는지 보인다. 원격 기계의 변경을 이 PC 의 변경처럼 보이지 않는다.

### 2.2 하지 않는 것

- Akra 가 tool host 를 설치, 시작, 중지하는 것. plan 29 Q-DE16 을 유지한다. #3196 은 이 문서와 따로 간다.
- Akra 와 tool host 사이의 직접 네트워크 연결. tunnel 에는 listener 가 없다.
- 원격 tool host 의 능동 상태 확인. 도구를 한 번 불러 보는 확인은 턴과 한도를 쓴다.
- thread 안에서 tool host 를 바꾸는 것.
- tool host 사이의 파일 동기화.
- plan 29 위임의 tunnel 도구 허용 (`tool_access = "tunnel"`). 후속에서 이 문서의 tool host 목록을 다시 쓴다 (Q-38-1).

## 3. 조사한 사실

### 3.1 도구 호출의 길

```text
[이 PC] Akra Desktop ── ChatGPT 페이지 (위임 보기, 전용 partition)
                              │ 메시지 + connector 선택 (@tunnel-win, @tunnel-mac)
                              ▼
                ChatGPT ── OpenAI-hosted tunnel endpoint
                                 │ tunnel-client 가 밖으로 polling 한다
                   ┌─────────────┴──────────────┐
                   ▼                            ▼
       [Windows] tunnel-client + MCP    [Mac] tunnel-client + MCP
```

| 사실 | 근거 |
| --- | --- |
| `tunnel-client` 만 OpenAI control plane 과 통신한다. Local Agent 에는 HTTP listener 와 공개 포트가 없다 | akra-tunnel `docs/ARCHITECTURE.md` §데이터 흐름 |
| 도구를 실행할 기계는 메시지에 붙인 connector (app ID) 가 정한다 | plan 29 §8.4, `src/adapter/outbound/chatgpt_shim/tools.rs` (chip `[$<name>](app://<appId>)`) |
| MCP 도구는 그 기계의 사용자 권한으로 돈다. sandbox 가 아니다 | akra-tunnel `docs/ARCHITECTURE.md` §실행 경계 |
| Akra 는 tunnel 의 MCP 도구를 직접 부르지 않는다 | 3.2 의 표. 도구 호출은 모두 ChatGPT 를 거친다 |

### 3.2 Akra 가 tunnel 을 직접 확인하는 곳

| # | 하는 일 | 위치 | 쓰는 곳 | 전송을 막는가 |
| --- | --- | --- | --- | --- |
| 1 | 프로세스 실행: `AkraTunnel\bin\tunnel-client.exe runtimes status <alias> --json`, `health --require-control-plane-poll`. 시간 제한 1.2초 | `desktop/src/main/delegatedTunnelStatus.ts:80` | Tunnel 패널, 송신마다 driver `pageFor`, driver `status()` | 아니요. 연결 값은 표시만 한다 |
| 2 | 설치 확인 (파일): `runtime/cokacremote/.akra-runtime.json`, `stdio-server.js` 의 SHA-256 | `delegatedTunnelStatus.ts:19` (`TunnelRuntimeService`) | driver 시작 (`desktop/src/main/index.ts:462`), 송신 (`delegatedChatDriver.ts` `pageFor`) | **예.** `ready` 가 아니면 driver 가 시작하지 않는다. 송신은 `chat_tunnel_missing` 또는 `chat_tunnel_invalid` 로 거절된다 |
| 3 | host 임대 `host-lease-v1` 과 작업 저장소 `chat-jobs-v1` (tunnel home 안) | `delegatedChatDriver.ts:375`, `hostLeaseState.ts` | driver, 패널의 "위임 실행기" | **예.** 다른 앱이 임대를 쥐면 `chat_host_busy` |
| 4 | 이미지 작업 기록 `image-worker/jobs` | `desktop/src/main/tunnelImageJobs.ts` | "이미지 작업 보기" | 아니요 |
| 5 | 참고용 도구 결과 `observation-v1` 폴더 | `src/adapter/outbound/chatgpt_shim/observation.rs` | shim 의 도구 카드 (D1) | 아니요. 없으면 결과는 모름이다 |

- Rust 의 `ChatBackendStatus.tunnel` (`src/domain/delegation.rs:336`) 은 Desktop 이 보낸 값을 옮기기만 한다. 이 값으로
  판단하는 코드는 없다.
- `akra-tunnel-core` 의 chat 부분 (`chat.mjs`, 0.2.2) 은 tunnel 런타임과 통신하지 않는다. pipe, `call_observed`, 프로세스
  실행이 없다. Q-D3-6 이 home 공유의 근거로 든 `call_observed` 는 Desktop 에서 쓰이지 않는다.

### 3.3 "이 PC" 가정

| # | 가정 | 위치 | 결과 |
| --- | --- | --- | --- |
| A | driver 는 로컬 tunnel 설치가 `ready` 일 때만 돈다 | 3.2 의 2번 | 원격 host 만 쓰는 PC 에서 driver 가 시작하지 않는다. plan 29 §8.4 "tunnel 은 선택이다" 와도 어긋난다 |
| B | driver 의 임대와 작업 저장소가 tunnel home (`%APPDATA%\AkraTunnel`) 에 있다 | 3.2 의 3번, D3 Q-D3-6 | 같은 PC 의 Tunnel launcher 와 충돌한다 (2026-12-09 실측: `chat_host_busy`) |
| C | shim 의 connector 는 1개이다. Gateway 시작 때 1번 읽는다 | `$AKRA_HOME/chatgpt-shim/tools.json`, `src/composition/chatgpt_shim.rs` | `tunnel-mac` 을 고를 수 없다 |
| D | 참고용 도구 결과는 로컬 폴더에서 읽는다 | `tools.json` 의 `observationDirectory` | 원격 host 의 기록은 이 PC 에 없다 |
| E | tunnel 상태는 로컬 `tunnel-client` 로만 읽는다 | 3.2 의 1번 | 원격 host 의 상태를 알 수 없다 |
| F | thread 의 `cwd` 는 이 PC 의 절대 경로이다. 없으면 shim 의 home 이다 | `src/adapter/outbound/chatgpt_shim/host.rs` `start_thread` | 원격 host 에서 실행한 변경이 이 PC 저장소의 thread 처럼 보일 수 있다 |

### 3.4 tool host 의 continuation

- tool host 의 MCP 런타임은 도구 호출마다 그 기계의 continuation pipe 로 `call_observed` 를 보낸다
  (akra-tunnel `src/continuation-call-context.ts:32`). pipe 이름은 그 기계의 tunnel home 에서 나온다.
- 그 기계에서 launcher 가 continuation host 이면, launcher 가 이 신호를 받는다.
- launcher 가 Akra 가 보낸 대화를 등록하거나 이어 쓰는지는 확인하지 않았다 (§12). 이어 쓴다면 같은 대화를 두 driver 가
  건드린다. 이것은 원격 host 에서도, 같은 PC 에서 home 을 나눈 경우 (Q-38-3) 에도 생긴다.

### 3.5 기존 결정과의 관계

| 결정 | 지금 | 이 문서 |
| --- | --- | --- |
| plan 29 Q-DE16 | Akra 는 tunnel 의 연결과 감시를 맡지 않는다 | 유지한다 |
| plan 29 §8.4 | tunnel 은 선택이다. 글만 주고받는 작업은 tunnel 이 필요 없다 | 코드를 이 결정에 맞춘다 (가정 A) |
| D3 Q-D3-6 | Desktop 은 launcher 와 home 을 같이 쓴다. `tunnel` 근거는 같은 home 에서만 온다 | 바꾸자고 제안한다 (Q-38-3). 근거 (`call_observed`) 는 지금 쓰이지 않는다 (3.2) |
| D7-4, Q-D7-5 | home 하나에 host 하나. 뺏는 명령은 없다. 사용자가 한쪽을 끈다 | home 을 나누면 이 충돌이 없어진다 |
| plan 37 §9 | shim host 가 제거 단위이다 | 유지한다. tool host 목록과 묶기는 shim 안에 둔다 |

## 4. 구조

역할을 셋으로 나눈다.

| 역할 | 하는 일 | 위치 | 소유 |
| --- | --- | --- | --- |
| Chat driver | ChatGPT 페이지로 보내기, 관찰, 승인 카드 누르기 | 이 PC 의 Desktop main | akra-tunnel-core + Desktop |
| Thread host (shim) | thread 저장, 항목 재구성, tool host 묶기 | Gateway `chatgpt-poc` | akra-desktop Rust adapter |
| Tool host | MCP 도구 실행 | 어느 기계든 | akra-tunnel (launcher 또는 CLI) |

```text
Desktop renderer ── composer: tool host 선택, "실행 위치" 표시
  │ Codex v2 JSON-RPC (thread/start 에 tool host id)
Gateway
  └─ host chatgpt-poc (shim) ── tool host 목록 (tools.json v2), thread ↔ tool host
        │ ChatPageSubmit.connector = 그 thread 의 tool host
        ▼
Desktop main: chat driver ── Desktop 전용 chat home (임대, 작업 저장소)
        │ ChatGPT 페이지
        ▼
ChatGPT ─ OpenAI cloud ─▶ tool host (tunnel-win | tunnel-mac | ...)
```

- 세 역할은 OpenAI cloud 를 빼면 서로를 부르지 않는다. Tool host 는 Akra 를 모른다.
- "이 PC 의 tunnel" 은 tool host 목록의 한 항목 (`location: "local"`) 이다. 특별한 자리가 아니다.

## 5. 계약 (제안)

### 5.1 tool host 목록

`$AKRA_HOME/chatgpt-shim/tools.json` 의 v2 형식이다.

```json
{
  "version": 2,
  "toolHosts": [
    {
      "id": "win",
      "name": "tunnel-win",
      "appId": "asdk_app_...",
      "label": "Windows (이 PC)",
      "location": "local",
      "observationDirectory": "C:\\Users\\<user>\\AppData\\Roaming\\AkraTunnel\\logs\\request-audit\\observation-v1"
    },
    { "id": "mac", "name": "tunnel-mac", "appId": "asdk_app_...", "label": "Mac", "location": "remote" }
  ],
  "defaultToolHost": "win"
}
```

- `id`, `name`, `appId` 는 목록 안에서 하나뿐이어야 한다.
- `location` 은 `local` 또는 `remote` 이다. 사용자가 적는다. Akra 는 추측하지 않는다.
- `remote` 항목에 `observationDirectory` 가 있으면 파일 전체를 거절한다. 원격 기록은 이 PC 에 없다.
- `defaultToolHost` 는 없어도 된다. 없으면 새 thread 의 기본은 "도구 없음" 이다.
- v1 (`connector`, `observationDirectory`) 은 항목 하나 (`id: "default"`, `location: "local"`) 와 `defaultToolHost: "default"`
  로 읽는다. 파일은 다시 쓰지 않는다.
- 읽지 못하거나 형식이 틀리면 지금처럼 경고하고 도구 턴 없이 시작한다.
- 파일은 Gateway 시작 때 1번 읽는다 (Q-38-8).

### 5.2 thread 와 tool host 묶기

- `thread/start` 는 `akraToolHost` 를 받는다. 값은 tool host `id` 또는 `null` (도구 없음) 이다. 없으면 `defaultToolHost` 이다.
- 모르는 `id` 는 JSON-RPC 오류이다. thread 를 만들지 않는다.
- shim 은 고른 값을 `ThreadRecord` 에 저장한다 (`tool_host: Option<String>`). 그 thread 의 모든 턴은 이 값의
  connector 로 보낸다 (`ChatPageSubmit.connector`).
- thread 의 tool host 는 바뀌지 않는다. 목록에서 그 `id` 가 없어지면 그 thread 의 새 턴은 거절한다. 다른 host 로
  보내지 않는다.
- 필드가 없는 옛 thread 는 v1 의 connector, 곧 `default` 항목을 쓴다 (Q-38-5).
- thread 객체에 `akraToolHost: { id, label, location }` 를 더한다. Desktop 은 이 값으로 "실행 위치" 를 보인다.

### 5.3 chat driver

- driver 는 ChatGPT 로그인만 요구한다. 로컬 tunnel 설치를 보지 않는다 (가정 A 제거). `tunnel_missing`,
  `tunnel_invalid`, `chat_tunnel_*` 는 driver 의 이유에서 빠진다.
- 송신마다 `tunnel-client` 를 실행하지 않는다.
- driver 의 임대와 작업 저장소는 Desktop 전용 chat home 에 둔다 (Q-38-3 의 기본값). 위치: Desktop `userData` 아래
  `chat-host/`.
- 작업 기록 이행 (안전 조건):
  - 옛 home (`AkraTunnel`) 의 `chat-jobs-v1` 기록을 새 home 으로 1번 복사한다. 옛 기록은 지우지 않는다.
  - 복사는 옛 home 의 임대를 쥔 동안에만 한다. 쥐지 못하면 (launcher 가 host) 복사하지 않고 이유를 보인다.
  - 이유: 같은 request ID 의 기록이 새 home 에 없으면 core 가 그 ID 를 새 작업으로 보내 다시 보낼 수 있다.
    `send_uncertain` 을 다시 보내지 않는 규칙 (D7 계약) 을 지킨다.
- 같은 계정의 driver 가 둘 (Desktop, launcher) 이 될 수 있다. 요청 한도는 계정 단위이다 (plan 37 §4.8). cooldown 은
  프로세스마다 따로이다 (`chat.mjs` shortcut 주석).

### 5.4 상태 확인

- 3.2 의 1번과 2번 (프로세스 실행, 설치 확인) 은 "이 PC 의 tunnel" 표시에만 쓴다. driver 와 송신은 이것을 기다리지 않는다.
- Tunnel 패널은 tool host 목록을 보인다.
  - `local`: 지금의 설치, 연결 값.
  - `remote`: "원격, 확인 안 함". Akra 는 원격 host 를 확인하지 않는다.
- connector 를 고를 수 있는지는 송신 때 기존 chip 확인 (plan 37 C1) 이 본다. 원격 host 가 꺼져 있으면 ChatGPT 의
  도구 호출이 실패한다. shim 은 기존 "응답 없음" 문구 (`tools.rs` `UNANSWERED_NOTICE`) 로 보인다.

### 5.5 근거와 표시

- 도구 카드의 근거는 지금과 같다: 대화 기록의 호출 요청, 실행 미확인 (plan 37 §6).
- 참고용 결과 (D1) 는 `local` 항목의 `observationDirectory` 에서만 읽는다. `remote` thread 의 카드는
  "원격 host 의 결과는 이 PC 에 없습니다" 를 보인다.
- 명령, 파일 변경 카드의 분류 (plan 37 D2) 는 그 thread 의 tool host 의 app ID 와 맞는 요청에만 쓴다.

### 5.6 cwd 와 화면

- thread 의 `cwd` 는 지금처럼 이 PC 의 workspace 이다. Desktop 의 사이드바 묶음은 바뀌지 않는다.
- `remote` thread 는 배너와 composer 에 "실행 위치: <label> (원격)" 을 보인다. 변경, 그래프 패널이 이 thread 의 도구
  결과가 아니라는 것을 알린다.
- 원격 기계의 작업 폴더 (`defaultCwd`) 는 Akra 가 모른다. 표시하지 않는다 (Q-38-7).

## 6. 레이어 검토

| 변경 | 층 | 판정 |
| --- | --- | --- |
| tool host 목록 읽기 | composition (`src/composition/chatgpt_shim.rs`) | 기존 자리이다 |
| thread ↔ tool host 저장, 송신 connector 선택 | adapter/outbound (`chatgpt_shim/store.rs`, `host.rs`, `turn.rs`, `tools.rs`) | shim 안이다. domain, application 변경 없음 |
| `ChatPageConnector`, `ChatPageDriverPort` | application/port/outbound | 바꾸지 않는다. 값만 thread 마다 다르다 |
| driver 의 설치 조건 삭제, chat home 분리 | Desktop main | client 의 정책이 준다 (plan 18 "client 는 얇게") |
| composer 선택, "실행 위치" 표시 | Desktop renderer | 표시만 한다 |
| kernel | - | 변경 없음. kernel 은 PoC thread 를 모른다 (plan 37 §2.2) |
| plan 29 위임의 `ToolAccess` | domain | 이 문서의 범위 밖이다. 넓히면 domain 변경이다 (Q-38-1) |

- Akra 와 tool host 사이에 port 를 더하지 않는다. 둘 사이에는 직접 경계가 없다.
- plan 37 §9 의 제거 단위는 그대로이다. shim 을 지우면 tool host 목록과 묶기도 함께 지워진다. S1, S2 의 Desktop
  변경은 PoC 와 관계없이 남는다.

## 7. 조각 (제안)

| ID | 결과 하나 | 바뀌는 곳 | 선행 |
| --- | --- | --- | --- |
| S0 | tool host 의 continuation 이 Akra 대화를 등록하거나 이어 쓰는지 확인한다. 이어 쓰면 막는 방법을 정한다 | akra-tunnel (조사), 이 문서 | - |
| S1 | driver 가 로컬 tunnel 설치 없이 돈다. 송신마다 `tunnel-client` 를 실행하지 않는다 | Desktop main (`delegatedChatController.ts`, `delegatedChatDriver.ts`, `index.ts`) | - |
| S2 | driver 가 Desktop 전용 chat home 을 쓴다. 작업 기록을 안전하게 옮긴다 | Desktop main | S0, Q-38-3 |
| S3 | `tools.json` v2 와 v1 이행, 검증 | Rust shim, composition | - |
| S4 | thread 마다 tool host 를 고르고 저장한다. composer 선택과 "실행 위치" 표시 | Rust shim, Desktop renderer | S3 |
| S5 | 원격 thread 의 도구 카드 문구, Tunnel 패널의 tool host 목록 | Rust shim, Desktop | S3 |
| S6 | 실계정 검증: `tunnel-mac` thread 1턴, `tunnel-win` thread 1턴 | - | S1–S5 |

- S1 과 S3 은 서로 독립이다. 함께 시작할 수 있다.

## 8. 검증

- S1: driver 시작과 송신이 설치 `missing` 에서도 되는 단위 시험. fake Gateway e2e.
- S2: 옛 home 의 진행 중 작업이 새 home 에서 같은 request ID 로 관찰되는 시험. launcher 가 임대를 쥔 경우 복사하지
  않는 시험. 두 프로세스가 동시에 시작하는 경우.
- S3: v1, v2, 중복 `id`, `remote` + `observationDirectory`, 모르는 필드의 파싱 시험.
- S4: 서로 다른 tool host 의 두 thread 가 각자의 connector 로 보내는 shim 시험. 목록에서 빠진 host 의 thread 거절.
  옛 thread 의 `default`.
- S6: 실계정 송신. plan 37 의 상시 승인이 이 문서에도 적용되는지 사용자가 정한다 (Q-38-10).

## 9. 위험

- **두 driver 의 이어 쓰기.** 3.4 의 continuation 이 Akra 대화를 이어 쓰면 같은 대화에 메시지가 겹친다. S0 전에는
  S2 를 하지 않는다.
- **요청 한도.** 같은 계정의 driver 가 둘이면 요청 한도를 함께 쓴다. cooldown 은 서로 모른다.
- **원격 host 의 권한.** 원격 기계의 도구도 그 기계 사용자의 권한으로 돈다. Akra 의 승인과 sandbox 가 아니다. 배너가
  이것을 알린다 (plan 37 §8).
- **잘못된 `location`.** 사용자가 원격 host 를 `local` 로 적으면, 이 PC 의 상태와 관찰 기록을 그 host 의 것처럼 보인다.
  Akra 는 이것을 검사하지 못한다. 문서와 화면에 이 사실을 적는다.
- **작업 기록 이행.** 5.3 의 조건을 어기면 이미 보낸 메시지를 다시 보낼 수 있다.

## 10. 결정 (초안 기본값, 사용자 검토 중)

| ID | 질문 | 기본값 |
| --- | --- | --- |
| Q-38-1 | 범위 | plan 37 PoC (shim) 먼저. plan 29 위임은 후속에서 같은 목록을 쓴다. domain 변경 없음 |
| Q-38-2 | tool host 를 고르는 단위 | thread 마다 고정 |
| Q-38-3 | Desktop 과 launcher 의 home | Desktop 전용 chat home 으로 나눈다. 대안: 공유 유지 (launcher 를 끈다), D7-4 client 모드 |
| Q-38-4 | 원격 host 의 상태 | "원격, 확인 안 함" 으로 보인다. 능동 확인은 하지 않는다 |

## 11. 미결정

| ID | 질문 | 기본값 |
| --- | --- | --- |
| Q-38-5 | `tool_host` 필드가 없는 옛 thread | v1 connector (`default` 항목) 를 쓴다 |
| Q-38-6 | Desktop 이 composer 의 tool host 목록을 얻는 방법 | shim 의 읽기 메서드 `akra/toolHost/list` |
| Q-38-7 | 원격 기계의 작업 폴더 표시 | 표시하지 않는다. Akra 는 그 값을 모른다 |
| Q-38-8 | `tools.json` 변경의 반영 | Gateway 재시작 (지금과 같다) |
| Q-38-9 | 원격 host 의 참고 결과 (D1) | 없음. tool host 가 결과를 돌려주는 길은 후속에서 본다 |
| Q-38-10 | 실계정 검증의 승인 | plan 37 의 상시 승인을 이 문서의 S6 에도 적용하는지 사용자가 정한다 |
| Q-38-11 | 이미지 작업 기록 (3.2 의 4번) | 이 PC 의 tunnel home 에서만 읽는다. 원격 host 의 이미지 작업은 보이지 않는다 |

## 12. 확인하지 않은 것

- launcher 의 continuation 이 `call_observed` 를 받은 뒤 Akra 가 보낸 대화를 등록하거나 메시지를 보내는지 (S0).
- `tunnel-mac` connector 의 app ID 와 현재 상태. 2026-12-09 에는 꺼져 있다.
- Mac 에서 Desktop 을 실행하는 경우의 chat home 위치. 이 문서는 Windows 에서만 확인했다.
- 같은 계정으로 두 driver 가 동시에 돌 때의 실제 요청 한도.
