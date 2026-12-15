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
| F | thread 의 `cwd` 는 이 PC 의 절대 경로이다. 없으면 shim 의 home 이다. Desktop 은 이 값으로 사이드바를 묶고 패널의 범위를 정한다 | `src/adapter/outbound/chatgpt_shim/host.rs` `start_thread`, `desktop/src/renderer/sidebar/Sidebar.tsx`, `openThreadCwd` | 원격 host 에서 실행한 변경이 이 PC 저장소의 작업처럼 보인다 (5.6) |

### 3.4 tool host 의 continuation

- tool host 의 MCP 런타임은 도구 호출마다 그 기계의 continuation pipe 로 `call_observed` 를 보낸다
  (akra-tunnel `src/continuation-call-context.ts:32`). pipe 이름은 그 기계의 tunnel home 에서 나온다.
- 그 기계에서 launcher 가 continuation host 이면, launcher 가 이 신호를 받는다. ContinuationCallTransport 는
  openai-mcp (ChatGPT) 같은 ChatGPT caller 의 일반 도구 호출에서 call_observed 로 discovery 를 깨운다.
  Codex caller 만 이 wake 에서 제외한다.
- **S0 확인 (2026-12-09): 같은 대화가 자동 등록 대상이 될 수 있다.** 사용자가 continuation_auto 를
  enabled=true 로 명시 설정했고 해당 app ID 를 plugins 에 넣었다면, Launcher 는 최근 대화를 살핀다.
  ContinuationEnrollment.consider() 는 최신 user turn 의 native app mention 또는 저장된 tool call (tunnelUsed) 이
  일치하면 그 대화를 includeCurrentFailure=true, 기본 browser_auto 로 자동 등록한다. ContinuationCallTransport 의
  ChatGPT caller wake 와 이 등록 조건은 Akra 가 보낸 turn 을 구별하지 않는다. 따라서 자동 등록된 동일 대화를 Launcher 가
  감시하고, 확인된 실패 turn 을 후속 처리할 수 있다. 두 driver 가 같은 대화를 다룰 위험은 **실제 코드 경로로 확인**됐다.
- 자동 등록은 사용자의 continuation_auto 명시 opt-in 이 있어야 한다. 현재 설정이 켜져 있는지는 이 코드 조사만으로
  판정하지 않았다. 그러나 안전성 설계는 설정 상태를 추측할 수 없으므로 이 경로를 차단해야 한다.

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
- (S7, 구현됨) 파일이 없으면 계정의 Akra Tunnel connector 를 목록으로 쓴다. 연결한 connector 중 개인 MCP connector 를
  고르고, connector 마다 `tunnel_id` 를 확인한다. Akra 는 tunnel 이 어느 기계에서 도는지 모르므로 모두 `remote` 이다.
  기본 host 는 없다. `local` 이나 관찰 폴더가 필요하면 `tools.json` 을 쓴다. 파일이 있으면 (틀려도) 이 목록을 쓰지
  않는다. 마지막 목록은 `discovered-tools.json` 에 저장해 다시 시작할 때 바로 쓴다: 기존 thread 와 goal 이 "host
  제거" 로 막히지 않는다.

### 5.2 thread 와 tool host 묶기

- `thread/start` 는 `akraToolHost` 를 받는다. 값은 tool host `id` 또는 `null` (도구 없음) 이다. 없으면 `defaultToolHost` 이다.
- 모르는 `id` 는 JSON-RPC 오류이다. thread 를 만들지 않는다.
- shim 은 thread 를 만들 때 고른 항목의 스냅샷을 `ThreadRecord` 에 저장한다: `toolHost: { id, name, appId, location,
  label }`. `id` 만 저장하고 매 턴에 `tools.json` 에서 다시 해석하지 않는다. 다시 해석하면 운영자가 같은 `id` 의
  `appId` 를 바꾸거나 `id` 를 다시 쓸 때 thread 가 다른 기계로 조용히 보낸다.
- 매 턴 전에 shim 은 지금 목록에서 같은 `id` 의 항목을 찾고 스냅샷과 비교한다.
  - `name`, `appId`, `location` 이 모두 같으면 스냅샷의 `name` 과 `appId` 로 보낸다 (`ChatPageSubmit.connector`).
  - 항목이 없으면 새 턴을 거절한다 (`tool_host_removed`).
  - 셋 중 하나라도 다르면 새 턴을 거절한다 (`tool_host_changed`). 다른 항목으로 보내지 않는다.
  - `label` 만 다르면 보낸다. 화면은 스냅샷의 `label` 을 쓴다. 그래서 thread 를 만들 때의 실행 위치를 그대로 보인다.
- 페이지에서는 기존 chip 확인 (plan 37 C1) 이 고른 connector 의 `appId` 를 다시 확인한다.
- thread 의 tool host 는 바뀌지 않는다. 사용자가 다른 host 를 쓰려면 새 thread 를 만든다.
- 스냅샷이 없는 옛 thread (Q-38-5):
  - 새 턴을 거절한다 (`tool_host_unrecorded`). thread 는 계속 읽을 수 있다. 사용자는 새 thread 를 만든다.
  - 이유: v1 `tools.json` 은 thread 별 이력이 아니라 지금의 설정 하나이다. 과거 어느 때 `appId` 가 바뀌었다면, 지금
    값으로 옛 thread 를 모두 묶는 것은 틀린다. Akra 에는 thread 별 connector 이력이 없다.
  - 쓰지 않은 대안: 저장된 도구 호출 항목의 app ID 로 thread 마다 확인한다. 도구 호출이 없는 thread 는 근거가 없다.
    호출 기록은 ChatGPT 가 실제로 부른 connector 만 보인다. 옛 PoC thread 는 적어서 새 thread 를 만드는 편이 싸다.
- thread 객체에 `akraExecution` 을 더한다 (5.6). Desktop 은 이 값으로 "실행 위치" 를 보인다.

### 5.3 chat driver

- driver 는 ChatGPT 로그인만 요구한다. 로컬 tunnel 설치를 보지 않는다 (가정 A 제거). `tunnel_missing`,
  `tunnel_invalid`, `chat_tunnel_*` 는 driver 의 이유에서 빠진다.
- 송신마다 `tunnel-client` 를 실행하지 않는다.
- driver 의 임대와 작업 저장소는 Desktop 전용 chat home 에 둔다 (Q-38-3 의 기본값). 위치: Desktop `userData` 아래
  `chat-host/`. 옮기는 규칙은 5.3.1 이다.
- 같은 계정의 driver 가 둘 (Desktop, launcher) 이 될 수 있다. 요청 한도는 계정 단위이다 (plan 37 §4.8). cooldown 은
  프로세스마다 따로이다 (`chat.mjs` shortcut 주석).

#### 5.3.1 chat home 이전

두 home 의 임대는 서로를 막지 않는다. 그래서 "복사할 때 옛 home 의 임대를 쥐었다" 만으로는 중복 송신을 막지 못한다.
복사 뒤에 임대가 풀리면 launcher 가 옛 home 의 host 가 되어 옛 작업을 다시 시작할 수 있기 때문이다. 이 절은 이전이
원자적이고, 이전 뒤에 Desktop 의 작업이 두 home 에서 동시에 살아 있지 않게 하는 규칙이다.

1. **home 은 하나만 쓴다.** driver 는 시작할 때마다 4번의 복구를 먼저 끝낸다. 복구의 판정이 쓸 home 을 정한다.
   "이전 끝남" 이면 새 home 을 쓴다. "이전 전" 이면 옛 home 을 쓴다 (지금의 동작: launcher 와 임대를 같이 쓴다).
   그 밖의 판정에서는 driver 가 시작하지 않는다.
2. **이전의 조건.** 아래가 모두 맞을 때만 이전한다. 하나라도 틀리면 이전하지 않고 옛 home 을 계속 쓴다. 다음 시작 때
   다시 확인한다.
   - Desktop 이 옛 home 과 새 home 의 임대를 둘 다 쥐었다. 순서는 옛 home 다음 새 home 이다. 이전이 끝날 때까지 둘 다
     쥔다. 그동안 launcher 는 옛 home 의 host 가 되지 못한다.
   - 옛 저장소에 끝나지 않은 작업이 없다. 줄에 있는 작업, 보내는 중인 작업, 보냈지만 끝나지 않은 작업이 없다.
   - 옛 저장소에 `send_uncertain` 작업이 없다. 이 작업은 사용자가 먼저 처리한다. 다시 보내지 않는다 (D7 계약).
3. **순서.** 이전 하나는 transaction 하나이다. transaction 은 새 uuid 를 가진다.
   1. 새 home 에 `chat-jobs-v1.staging-<uuid>/` 를 만들고 옛 `chat-jobs-v1` 의 기록을 복사한다. 기록마다 fsync 한다.
   2. 마지막으로 같은 폴더에 `.akra-migration.json` 을 쓰고 fsync 한다. 이 파일은 uuid, 옛 home 의 실제 경로, 기록 이름
      목록과 내용 digest 를 가진다. 이 파일이 있으면 1단계의 기록이 모두 저장된 것이다.
   3. staging 폴더를 `chat-jobs-v1` 로 옮긴다. 덮어쓰지 않는 rename 이다.
   4. 표식 `migration-v1.json` 을 쓴다. 표식은 transaction uuid 를 가진다. 임시 파일에 쓰고 fsync 한 뒤 덮어쓰지 않는
      rename 으로 놓는다.
   5. 두 임대를 놓는다.
   - 3단계와 4단계의 rename 은 내구성이 있어야 한다 (durable rename). rename 뒤에 새 home 폴더의 항목까지 저장소에
     내려가야 다음 단계로 간다.
     - POSIX: rename 뒤에 부모 폴더를 열어 fsync 한다.
     - Windows: Node 에는 폴더를 flush 하는 API 가 없다. `akra-tunnel-core` 의 `syncDirectory` 는 win32 에서 아무것도
       하지 않는다 (`host-lease.mjs:8`). Akra Rust 에는 write-through rename 이 있다: `MoveFileExW` 와
       `MOVEFILE_WRITE_THROUGH`, `ReplaceFileW` 와 `REPLACEFILE_WRITE_THROUGH` (`src/configuration.rs`
       `replace_configuration_file`). Windows 의 3, 4단계는 이 방식을 쓴다 (Q-38-12). Node 만으로는 Windows 에서 S2 를
       하지 않는다.
   - 옛 home 은 읽기만 한다. 옛 기록을 지우거나 고치지 않는다.
4. **복구.** 원칙은 둘이다.
   - **앞으로만 간다.** 이전이 commit 되었을 수 있는 상태이면, 되돌리지 않고 끝까지 진행한다.
   - **자동으로 지우지 않는다.** `chat-jobs-v1` 과 staging 은 driver 가 쓴 기록을 가질 수 있다. 복구는 이것들을 지우지
     않는다. 정리는 사용자의 명시적 동작으로만 한다.

   driver 가 시작하기 전에 상태를 아래 표로 판정한다. "맞다" 는 uuid 가 같고, 목록의 기록 이름이 모두 있다는 뜻이다.
   commit 뒤에는 core 가 기록을 고칠 수 있으므로 내용 digest 는 비교하지 않는다.

   | 표식 | `chat-jobs-v1` | `chat-jobs-v1.staging-<uuid>` | 판정 | 동작 |
   | --- | --- | --- | --- | --- |
   | 없음 | 없음 | 없음 | 이전 전 | 옛 home 을 쓴다. 2번의 조건이 맞으면 이전한다 |
   | 없음 | 없음 | 있음, `.akra-migration.json` 없음 | 1단계 중에 멈춤 | 그 staging 은 쓰지 않는다. 지우지 않고 진단에 보인다. 새 uuid 로 다시 이전할 수 있다 |
   | 없음 | 없음 | 있음, `.akra-migration.json` 맞음 | 3단계 전에 멈춤, 또는 3단계 rename 이 사라짐 | staging 을 `chat-jobs-v1` 로 옮기고 표식을 쓴다 (앞으로) |
   | 없음 | 있음, 안의 `.akra-migration.json` 맞음 | - | 4단계 전에 멈춤, 또는 표식 rename 이 사라짐 | 표식을 쓴다 (앞으로). 지우지 않는다 |
   | 없음 | 있음, `.akra-migration.json` 이 없거나 맞지 않음 | - | 출처 모름 | `chat_home_migration_broken`. 보내지 않는다. 지우지 않는다 |
   | 있음 | 있음, 표식과 맞음 | - | 이전 끝남 | 새 home 을 쓴다 |
   | 있음 | 없음 | 있음, 표식과 맞음 | 3단계 rename 이 사라짐 | staging 을 `chat-jobs-v1` 로 옮긴다 (앞으로) |
   | 있음 | 없음, 또는 표식과 맞지 않음 | 표식과 맞는 것 없음 | 손상 | `chat_home_migration_broken`. 보내지 않는다. 지우지 않는다 |

   - "앞으로" 의 동작도 3번의 durable rename 을 쓴다. 중간에 멈추면 다음 시작에서 같은 표로 다시 판정한다.
   - 옛 home 으로 돌아가는 판정은 "이전 전" 하나뿐이다. 그 상태에는 commit 의 흔적이 없다. 그래서 driver 가 새 home 에서
     돈 뒤에 옛 home 으로 돌아가는 일은 없다.
5. **이전 뒤.** Desktop 은 옛 home 의 임대를 다시 잡지 않는다. 옛 `chat-jobs-v1` 을 읽거나 쓰지 않는다. 옛 저장소에는
   끝나지 않은 Desktop 작업이 없었으므로, launcher 가 옛 home 의 host 가 되어도 이어 받을 Desktop 작업이 없다.
   launcher 가 그 뒤에 만든 작업은 launcher 의 것이다.
6. **launcher 가 임대를 쥐면.** 이전을 하지 못한다. Desktop 은 옛 home 에 남고 지금처럼 `chat_host_busy` 를 보인다.
   화면은 "Tunnel launcher 를 한 번 끄면 이전합니다" 를 알린다.
7. **같은 대화의 동시 조작.** 이전은 작업 기록의 중복만 막는다. tool host 의 continuation 이 Akra 대화를 이어 쓰는
   문제 (3.4) 는 따로 남는다. 아래 중 하나가 있기 전에는 S2 를 시작하지 않는다. 없으면 Q-38-3 의 대안 (공유 유지) 을
   쓴다.
   - ~~S0 이 launcher 의 continuation 이 Akra 가 보낸 대화를 등록하지도, 이어 쓰지도 않는다는 것을 보인다.~~
     **S0 결과: 이 조건은 충족되지 않는다.** 기존 코드가 동일 대화를 자동 등록할 수 있음을 확인했다.
   - akra-tunnel 에 막는 장치를 구현한다. 예: Akra 가 보낸 대화의 source/tag provenance 를 확인해 continuation 이
     등록과 재개를 건너뛴다. 신뢰할 수 있는 출처 식별을 검증해야 한다.
   - 두 앱이 함께 지키는 계정 단위의 임대 하나를 구현한다. akra-tunnel-core 와 launcher 의 변경이 필요하다.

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
- 명령, 파일 변경 카드의 분류 (plan 37 D2) 는 그 thread 의 스냅샷 `appId` 와 맞는 요청에만 쓴다.

### 5.6 cwd 와 화면

Desktop 은 thread 의 `cwd` 를 두 가지에 쓴다.
- 사이드바는 thread 를 `cwd` 의 폴더로 묶는다 (`desktop/src/renderer/sidebar/Sidebar.tsx`, plan 17 D-16).
- 패널은 열린 thread 의 `cwd` 를 범위로 쓴다: `openThreadCwd` (`session/desktopStore.ts`) 를 쓰는 변경, 그래프, 작업
  탭, diff 의견 선택, 그리고 `transcript.cwd` 를 쓰는 `TurnChanges`.

원격 thread 가 이 PC 의 `cwd` 를 가지면, 원격 기계의 파일 변경과 명령 결과가 이 PC 저장소의 작업처럼 보인다. 배너만으로는
이 의미를 지우지 못한다. 그래서 데이터와 화면에서 둘을 나눈다.

- **데이터.** `ThreadRecord` 는 이 PC 의 workspace (`workspace: Option<String>`) 와 실행 스냅샷 (`toolHost`) 을 따로
  가진다.
  - `local` 이거나 도구가 없는 thread: `workspace` 는 `thread/start` 의 `cwd` 이다. 지금과 같다.
  - `remote` thread: `workspace` 는 없다. shim 은 `thread/start` 의 `cwd` 를 쓰지 않는다.
- **wire.** Codex v2 의 `Thread.cwd` 는 반드시 있는 문자열이다. `remote` thread 에는 shim 자기 폴더
  (`$AKRA_HOME/chatgpt-shim`) 를 준다. 이 값은 사용자의 workspace 가 아니다. 원격 기계의 실행 폴더도 아니다.
  thread 객체에 `akraExecution: { toolHost: { id, label, location }, workspace: string | null }` 을 더한다. Desktop 은
  `cwd` 가 아니라 이 값으로 판단한다.
- **Desktop 의 규칙 (`location: "remote"`).**
  - 사이드바는 thread 를 이 PC 의 폴더 아래에 두지 않는다. "원격 · <label>" 묶음에 둔다.
  - `openThreadCwd` 는 `null` 이다. 위의 패널들은 이 thread 에 이 PC 의 범위를 쓰지 않는다. 이 PC 의 diff, git
    graph, 파일 변경 요약은 이 thread 의 결과를 이 PC 저장소에 붙이지 않는다.
  - 명령, 파일 변경 카드에는 이 PC 의 파일 동작 (파일 열기, diff, 되돌리기, 의견) 이 없다. 경로는 원격 기계의 글로만
    보인다.
  - 배너와 composer 는 "실행 위치: <label> (원격)" 을 보인다.
- **`local` thread 의 한계 (지금과 같다).** 도구는 이 PC 에서 돌지만, 실행 폴더는 tunnel 의 `defaultCwd`
  (`AkraTunnel\config.json`) 이다. thread 의 `cwd` 가 아니다. 이 문서는 이 동작을 바꾸지 않는다 (plan 37 의 범위).
- 원격 기계의 작업 폴더 (`defaultCwd`) 는 Akra 가 모른다. 표시하지 않는다 (Q-38-7).

## 6. 레이어 검토

| 변경 | 층 | 판정 |
| --- | --- | --- |
| tool host 목록 읽기 | composition (`src/composition/chatgpt_shim.rs`) | 기존 자리이다 |
| thread ↔ tool host 저장, 송신 connector 선택 | adapter/outbound (`chatgpt_shim/store.rs`, `host.rs`, `turn.rs`, `tools.rs`) | shim 안이다. domain, application 변경 없음 |
| `ChatPageConnector`, `ChatPageDriverPort` | application/port/outbound | 바꾸지 않는다. 값만 thread 마다 다르다 |
| driver 의 설치 조건 삭제, chat home 분리 | Desktop main | client 의 정책이 준다 (plan 18 "client 는 얇게") |
| Windows durable rename helper (Q-38-12) | Rust 의 filesystem adapter 와 그것을 부르는 실행 파일 명령 | 기존 write-through 방식을 다시 쓴다. domain, application 변경 없음 |
| composer 선택, "실행 위치" 표시, 원격 thread 의 사이드바 묶음과 패널 제외 | Desktop renderer | 표시 규칙이다. 판단의 근거는 shim 이 준 `akraExecution` 이다 |
| kernel | - | 변경 없음. kernel 은 PoC thread 를 모른다 (plan 37 §2.2) |
| plan 29 위임의 `ToolAccess` | domain | 이 문서의 범위 밖이다. 넓히면 domain 변경이다 (Q-38-1) |

- Akra 와 tool host 사이에 port 를 더하지 않는다. 둘 사이에는 직접 경계가 없다.
- plan 37 §9 의 제거 단위는 그대로이다. shim 을 지우면 tool host 목록과 묶기도 함께 지워진다. S1, S2 의 Desktop
  변경은 PoC 와 관계없이 남는다.

## 7. 조각 (제안)

| ID | 결과 하나 | 바뀌는 곳 | 선행 |
| --- | --- | --- | --- |
| S0 | **완료(위험 확인).** ChatGPT caller wake 와 continuation_auto 등록 조건을 코드·기존 테스트로 검증했다. opt-in 시 Akra 대화도 등록될 수 있어 S2 차단 장치가 필요하다 | akra-tunnel (조사), 이 문서 | - |
| S1 | **구현됨.** driver 가 로컬 tunnel 설치 없이 돈다. 송신마다 `tunnel-client` 를 실행하지 않는다. [#3326](https://github.com/RefinedStone/akra-desktop/pull/3326) | Desktop main (`delegatedChatController.ts`, `delegatedChatDriver.ts`, `index.ts`) | - |
| S2 | **구현됨.** driver 가 Desktop 전용 chat home 을 쓴다. 5.3.1 의 규칙으로 작업 기록을 옮긴다. [#3342](https://github.com/RefinedStone/akra-desktop/pull/3342) | Desktop main, Gateway | S0 (또는 5.3.1 의 7번 장치), Q-38-3 |
| S3 | **구현됨.** `tools.json` v2 파싱과 v1 읽기 호환을 검증했다. [#3326](https://github.com/RefinedStone/akra-desktop/pull/3326) | Rust shim, composition | - |
| S4 | **구현됨 (이 PR).** thread 마다 tool host 스냅샷을 저장하고 매 턴 비교한다. 옛 thread 이행. 사이드바의 새 대화 선택과 "실행 위치" 표시 | Rust shim, Desktop renderer | S3 |
| S4b | **구현됨 (이 PR).** 원격 thread 의 workspace 분리: `akraExecution`, 이 PC 패널에서 제외. Desktop 은 이미 원격 host 구역에 따로 묶고 `cwd` 를 보내지 않는다. ChatGPT 도구 카드에는 원래 파일 동작이 없다 | Rust shim, Desktop renderer | S4 |
| S5 | **구현됨.** 원격 thread 의 도구 카드 문구 (이 PR), Tunnel 패널의 tool host 목록 (#3328) | Rust shim, Desktop | S3 |
| S6 | 실계정 검증: `tunnel-mac` thread 1턴, `tunnel-win` thread 1턴 | - | S1–S5 |
| S7 | **구현됨.** `tools.json` 이 없으면 ChatGPT 계정의 tunnel connector 를 `remote` host 로 찾는다 (5.1). 실계정에서 `toolHost/list` 와 `thread/start` 로 확인함 (턴 없음) | Rust adapter (`cloud_connectors.rs`), shim composition, Desktop Tunnel 패널 문구 | S3 |

- S1 과 S3 은 서로 독립이다. 함께 시작할 수 있다.

## 8. 검증

- S0: akra-tunnel test/continuation-enrollment.test.ts 의 "forwards ordinary calls byte-for-byte, wakes discovery once" 와
  "does not inspect/enroll before policy opt-in; then registers the first failed turn without manual start",
  "enrolls a verified native mention while the first response is still rendering" 시험으로 호출 wake, 명시 opt-in,
  native app mention, 첫 실패 turn 자동 등록을 각각 확인한다. 이 조합은 같은 대화가 등록될 수 있음을 보이며, 현재 코드에는
  Akra-originated turn 을 제외하는 조건이 없었던 S0 조사 시점의 결과이다. 이후
  [Core #39](https://github.com/RefinedStone/akra-tunnel-core/pull/39)와
  [Tunnel #105](https://github.com/akra-devs/akra-tunnel/pull/105)에서 화면에 보이는 Akra 표식으로 자동 등록과 기존 감시의 재개를 막는
  경로를 병합했다. 두 앱이 실제로 같은 대화를 조작하는 환경의 인수 검증과 S2 저장소 이전 작업은 남아 있다.
- S1: driver 시작과 송신이 설치 `missing` 에서도 되는 단위 시험. fake Gateway e2e.
- S2:
  - 옛 저장소에 끝나지 않은 작업이나 `send_uncertain` 이 있으면 이전하지 않는 시험.
  - 4번 표의 모든 줄을 fixture 로 만들어 판정과 동작을 확인하는 시험. rename 이 사라진 경우 (표식만 있음, staging 만
    있음) 를 포함한다. 어느 경우에도 `chat-jobs-v1` 과 staging 을 지우지 않는 것을 확인한다.
  - 3번 순서의 각 단계 바로 뒤에 프로세스를 강제로 끝내고 다시 시작하는 시험. 결과는 "이전 끝남" 또는 "이전 전" 이고,
    driver 가 새 home 에서 쓴 기록은 남는다.
  - commit 뒤에 driver 가 새 기록을 쓴 상태에서 표식만 사라진 fixture: 복구가 표식을 다시 쓰고 새 기록을 지키는 시험.
  - Windows 의 3, 4단계가 write-through rename 을 쓰는 시험 (Q-38-12). 실제 전원 차단은 시험하지 못한다. fixture 가
    사라진 rename 을 흉내 낸다.
  - launcher 가 옛 home 의 임대를 쥔 경우 이전하지 않는 시험. Desktop 두 프로세스가 동시에 시작하는 경우.
  - 이전한 끝난 작업의 request ID 를 다시 받으면 보내지 않고 옛 결과를 돌려주는 시험.
- S3: v1, v2, 중복 `id`, `remote` + `observationDirectory`, 모르는 필드의 파싱 시험.
- S4:
  - 서로 다른 tool host 의 두 thread 가 각자의 connector 로 보내는 shim 시험.
  - 같은 `id` 의 `appId`, `name`, `location` 이 바뀌면 거절하고, `label` 만 바뀌면 보내는 시험.
  - 목록에서 빠진 host 의 thread 거절.
  - 스냅샷이 없는 옛 thread 는 `tool_host_unrecorded` 로 거절한다. `appId` 를 바꾸기 전과 뒤에 만든 thread 를 함께
    가진 fixture 에서 모두 거절하는 것을 확인한다. 옛 thread 는 계속 읽힌다.
- S4b: 원격 thread 가 사이드바의 이 PC 폴더에 없고, 변경, 그래프, `TurnChanges` 가 범위를 쓰지 않는 Desktop 시험.
  명령, 파일 변경 카드에 이 PC 의 파일 동작이 없는 시험.
- S6: 실계정 송신. plan 37 의 상시 승인이 이 문서에도 적용되는지 사용자가 정한다 (Q-38-10).

## 9. 위험

- **두 driver 의 이어 쓰기.** 3.4 의 continuation 이 Akra 대화를 이어 쓰면 같은 대화에 메시지가 겹친다. 5.3.1 의
  7번 조건이 맞기 전에는 S2 를 하지 않는다.
- **요청 한도.** 같은 계정의 driver 가 둘이면 요청 한도를 함께 쓴다. cooldown 은 서로 모른다.
- **원격 host 의 권한.** 원격 기계의 도구도 그 기계 사용자의 권한으로 돈다. Akra 의 승인과 sandbox 가 아니다. 배너가
  이것을 알린다 (plan 37 §8).
- **잘못된 `location`.** 사용자가 원격 host 를 `local` 로 적으면, 이 PC 의 상태와 관찰 기록을 그 host 의 것처럼 보인다.
  Akra 는 이것을 검사하지 못한다. 문서와 화면에 이 사실을 적는다.
- **작업 기록 이행.** 5.3.1 의 조건을 어기면 이미 보낸 메시지를 다시 보낼 수 있다.
- **설정 변경과 실행 위치.** thread 가 매 턴 `tools.json` 을 다시 해석하면 다른 기계로 보낼 수 있다. 5.2 의 스냅샷
  비교가 이것을 막는다.
- **원격 결과의 오인.** 원격 thread 를 이 PC 의 workspace 에 묶으면 원격 변경을 이 PC 의 작업으로 오인한다. 5.6 의
  분리가 이것을 막는다.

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
| Q-38-5 | 스냅샷이 없는 옛 thread | 새 턴을 거절한다 (`tool_host_unrecorded`). 읽기는 된다. 사용자는 새 thread 를 만든다 (5.2) |
| Q-38-6 | Desktop 이 composer 의 tool host 목록을 얻는 방법 | shim 의 읽기 메서드 `toolHost/list`. `akra/*` 는 Gateway 가 직접 답하고 host 로 보내지 않는다 |
| Q-38-7 | 원격 기계의 작업 폴더 표시 | 표시하지 않는다. Akra 는 그 값을 모른다 |
| Q-38-8 | `tools.json` 변경의 반영 | Gateway 재시작 (지금과 같다) |
| Q-38-9 | 원격 host 의 참고 결과 (D1) | 없음. tool host 가 결과를 돌려주는 길은 후속에서 본다 |
| Q-38-10 | 실계정 검증의 승인 | plan 37 의 상시 승인을 이 문서의 S6 에도 적용하는지 사용자가 정한다 |
| Q-38-11 | 이미지 작업 기록 (3.2 의 4번) | 이 PC 의 tunnel home 에서만 읽는다. 원격 host 의 이미지 작업은 보이지 않는다 |
| Q-38-12 | Windows 의 durable rename (5.3.1 의 3번) 을 어디에서 하는가 | Rust helper 이다. 기존 `replace_configuration_file` 의 write-through 방식을 쓴다. Desktop main 이 두 임대를 쥔 채로 helper 를 실행한다. helper 의 자리 (`akra` CLI 의 명령, 또는 Gateway 실행 파일) 는 S2 에서 정한다. domain 은 바뀌지 않는다 |

## 12. 확인하지 않은 것

- Launcher 의 실제 사용자 설정에서 continuation_auto 가 켜져 있는지는 확인하지 않았다. S0 은 설정이 켜진 경우의
  코드 경로와 자동 등록 가능성을 검증했으며, 실제 운영 대화에서 두 driver 가 동시에 메시지를 보낸 사실까지 주장하지 않는다.
- `tunnel-mac` connector 의 app ID 와 현재 상태. 2026-12-09 에는 꺼져 있다.
- Mac 에서 Desktop 을 실행하는 경우의 chat home 위치. 이 문서는 Windows 에서만 확인했다.
- 같은 계정으로 두 driver 가 동시에 돌 때의 실제 요청 한도.
- akra-tunnel-core 의 작업 상태 가운데 어느 값이 "끝난 작업" 인지의 정확한 목록 (5.3.1 의 2번). S2 에서 확인한다.
- akra-tunnel-core 가 `chat-jobs-v1` 안의 낯선 파일 (`.akra-migration.json`) 을 무시하는지. 기록은 이름으로 읽는다
  (`chat.mjs:118`). 폴더를 나열하는 코드가 있는지는 S2 에서 확인한다.
- Windows 에서 write-through 없이 rename 한 경우 NTFS 가 항목의 순서를 지키는지. 이 문서는 그것에 기대지 않는다
  (Q-38-12).
- `TurnChanges` 가 `chatgpt-poc` host 의 thread 에 실제로 이 PC 의 변경을 계산하는지. 5.6 은 코드에서 `cwd` 를
  범위로 쓰는 것만 확인했다.
