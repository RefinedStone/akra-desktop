# plan 36 실제 모델 턴 기록 (#3166, #3163)

2026-12-08. 기준 source: `dev@d9a699c08`. codex-cli 0.172.0 (Homebrew), macOS. 사용자가 실제 모델 턴을 허락한 뒤에
실행했다. 대화 내용, 계정 정보는 적지 않는다.

## 1. codex 의 MCP 도구 시간 제한과 승인 (Akra 밖의 대조 시험)

방법: `codex app-server` 를 stdio 로 직접 띄운다. `thread/start` 에 `ephemeral: true` 와 시험용 stdio MCP 서버
`probe` (도구 `probe_sleep(seconds)`: 받은 초만큼 기다린 뒤 답한다)를 `config` 로 넣는다. 모델에게 그 도구를 한 번
부르게 한다. 승인 정책은 사용자의 기본값 `approval_policy = "never"` 이다.

| 조건 | 결과 |
| --- | --- |
| annotation 없음, 승인 설정 없음, 2초 | 직접 호출이 실패한다: `MCP tool call requires approval, but approval policy is never` (0 ms) |
| `annotations.readOnlyHint = true`, 2초 | `completed`, 2,004 ms |
| `mcp_servers.probe.default_tools_approval_mode = "approve"`, 2초 | `completed`, 2,002 ms |
| `tool_timeout_sec` 설정 없음, 75초 | `completed`, 75,002 ms. 기본 시간 제한 60초가 적용되지 않았다 |
| `tool_timeout_sec` 설정 없음, 12초 | `completed`, 12,002 ms |
| `tool_timeout_sec = 5`, 10초 | `failed`: `timed out awaiting tools/call after 5s` (5,002 ms) |

결론: codex 0.172.0 에서 stdio MCP 도구 호출은 `tool_timeout_sec` 을 주지 않으면 75초 동안 끊기지 않았다. 설정한
값은 지킨다. `ui_wait` 의 한도 10초는 기본 상태와 60초 설정 어느 쪽에서도 시간 제한 안에 든다.

## 2. Akra Desktop 의 실제 경로

방법: 이 source 의 `akra-gateway` (임시 `AKRA_HOME`) 와 숨긴 Desktop 창을 띄운다. 설정 "AI 화면 조작" 을 켠다.
폴더의 새 스레드에서 입력창으로 한 번 보낸다. 지시: `ui_snapshot` 한 번, `ui_wait(timeout_ms=3000)` 한 번, 다른
도구·명령·파일 수정 금지.

- 모델은 codex 의 `exec` (code mode) 안에서 `tools.mcp__akra_desktop__ui_snapshot` 과 `ui_wait` 를 불렀다. 두 도구
  모두 `status: done` 이다. `exec` 의 wall time 은 3.3초이다 (snapshot + 3초 기다림).
- `ui_snapshot`: `window view=thread thread=<id> panel=none` 과 입력창 표면 (`field message`, `action send [commit]
  disabled`). 허용 목록 밖의 칸은 없다.
- `ui_wait`: `{"events":[],"resync":false,"watching":true}`. 현재 cursor 뒤의 사건이 없고, 화면 사건이 턴을 시작하지
  않았다.
- `approval_policy = "never"` 에서 승인 거절은 없었다. 같은 설정에서 "exec 없이 직접 부르라" 고 지시하면 모델은 "이
  세션에서 직접 호출할 수 없다" 고 답했다. 이 스레드에서 `akra_desktop` 도구는 `exec` 로만 노출되었다. 앞으로 codex 가
  직접 호출로 노출하면 1절의 승인 거절이 생길 수 있다. 그때는 등록 설정에 `default_tools_approval_mode` 를 둔다.

환경 주의: `AKRA_HOME` 의 경로가 길면 broker 가 `private IPC path is too long; shorten AKRA_HOME` 으로 끝나고
Desktop 은 "Browser broker is closed." 뒤에 도구 없이 대화를 시작한다. macOS 의 기본 `TMPDIR`
(`/var/folders/...`) 가 그 예이다. 짧은 경로 (`/tmp/ak.XXXX`) 를 쓴다. 같은 이유로 broker 를 쓰는 화면 시험도
`TMPDIR=/private/tmp/` 로 돌린다.

## 3. broker 가 필요한 화면 시험 (CI 밖)

같은 source 에서 `TMPDIR=/private/tmp/ AKRA_GATEWAY_BIN=<debug akra-gateway> node test/e2e/<spec>.mjs` 로 실행했다.
모델 턴은 없다 (가짜 Gateway).

| spec | 결과 |
| --- | --- |
| `agent-fill.mjs` | PASS 21, FAIL 0 |
| `agent-composer.mjs` | PASS 14, FAIL 0 |
| `agent-invoke.mjs` | PASS 17, FAIL 0 |
| `agent-elements.mjs` | PASS 16, FAIL 0 |
| `agent-events.mjs` | PASS 15, FAIL 0 |
| `agent-ask.mjs`, `agent-view.mjs` | exit 0 |

## 4. MCP 프로세스의 메모리

새로 재지 않았다. #3179 의 Windows 측정값 (helper 1개 working set 37.4 MB, debug broker 14.4 MB) 을 쓴다. 등록 32개
동시 부하는 재지 않았다.
