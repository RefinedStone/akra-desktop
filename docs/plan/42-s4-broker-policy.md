# 42-S4. broker, MCP 묶음, 앱 정책, 사용자 통제

상태: **Proposed** · 상위: [plan 42](42-akra-computer-use.md) · 선행: S1(읽기), S2(동작) · 후속: S5 ·
참고: [42-ref](42-ref-official-engine.md) §6, §7 · 기존 구조: plan 36 §5, `desktop/src/browser-mcp/`, `desktop/src/main/browserAgentService.ts`

## 목표

Akra 대화의 모델이 `mcp__akra_desktop__computer_*` 도구를 부르면 Desktop main 이 정책을 확인하고 엔진 자식에게 보낸다.
앱 승인, 금지 대상, 사용자 개입 멈춤, 잠금, 턴 끝 정리를 여기서 강제한다.

## 흐름

```text
codex app-server
  └─ akra_desktop MCP (desktop/src/browser-mcp/main.ts, 묶음 computer)
       └─ broker (akra-gateway desktop-browser-bridge)  ── 기존
            └─ Desktop main: ComputerAgentService (새)
                 ├─ 정책: 승인, 금지, 위험도
                 ├─ 통제: 개입 멈춤, Esc, 턴 끝, 잠금
                 └─ 엔진 자식: akra-gateway desktop-computer-use (stdio, S1)
```

## 바뀌는 곳

| 위치 | 내용 |
| --- | --- |
| `desktop/src/shared/computerAgent.ts` (새) | `COMPUTER_TOOL_NAMES`, 입력 타입, 상태 타입 |
| `desktop/src/shared/browserAgent.ts` | `TOOL_BUNDLES` 에 `computer`, `isToolBundle` 갱신 |
| `desktop/src/browser-mcp/tools.ts` | `computer_*` 도구 11개의 이름, 설명, 입력 스키마, 인자 검사 |
| `desktop/src/main/computerAgent/service.ts` (새) | `ComputerAgentService`: 호출 처리, 정책, 통제 |
| `desktop/src/main/computerAgent/engine.ts` (새) | 엔진 자식 관리. `BrowserAgentTransport` 의 spawn·프레임·기한 패턴을 따른다 |
| `desktop/src/main/computerAgent/policy.ts` (새) | 금지·고위험 목록, 승인 저장(`$AKRA_HOME/computer-use/policy.toml`) |
| `desktop/src/main/browserAgentService.ts` | `computer_*` 호출을 `ComputerAgentService` 로 넘긴다 |
| `crates/computer-use` | `turn_ended`, `stop`, 사용자 입력 감지 이벤트, 잠금 감시 |

## 도구 (모델이 보는 것)

| 도구 | 엔진 요청 |
| --- | --- |
| `computer_list_apps` | `list_apps` |
| `computer_app_state` | (승인 확인) → `app_state` |
| `computer_click`, `computer_type`, `computer_key`, `computer_scroll` | S2 |
| `computer_set_value`, `computer_drag`, `computer_paste`, `computer_select_text`, `computer_secondary_action` | S3 |

- 설명은 우리 글로 쓴다. 넣을 규칙: 앱마다 턴마다 먼저 `computer_app_state`, 동작 뒤 다시 읽기, 번호는 마지막 상태에서만 유효,
  키는 xdotool 이름, 긴 글과 한글은 `computer_paste`, 좌표는 마지막 스크린샷의 픽셀.
- 위험 동작 확인 정책(42-ref §7.4 의 네 단계)을 묶음 설명에 짧게 우리 글로 넣는다. 엔진은 이것을 강제하지 않는다.
- 결과 내용: 글은 `text` content, 그림은 `image` content(`image/jpeg`). 오류는 `isError: true` + 오류 이름과 다음 할 일 한 줄.

## 정책

### 판정 순서 (도구 호출마다, 엔진에 보내기 전)

1. 설정 "Mac 앱 조작"이 꺼져 있으면 `not_allowed`.
2. 원격 호스트의 대화이면 `not_allowed`(이 Mac 의 대화만).
3. 엔진에 `resolve_app` 을 물어 번들 ID 와 경로를 얻는다. 이후 이 호출은 경로로 고정한다.
4. 금지 목록이면 `forbidden`.
5. 승인 확인: `always` 목록(번들 ID + 경로) 또는 이 대화의 `session` 목록에 있으면 통과.
6. 없으면 MCP elicitation 으로 묻는다: 앱 이름, 경로, 위험도, 고위험이면 경고 한 줄. 선택지 "이 대화에서만", "항상", "거절".
   고위험 앱은 "항상" 을 주지 않는다. 거절이면 `not_allowed`.

### 목록 (`policy.ts`)

| 종류 | 내용 |
| --- | --- |
| 금지 | Akra Desktop 자신(패키지 번들 ID, 개발 실행 `com.github.Electron`), 터미널(42-ref §7.1 의 목록), Codex·ChatGPT 앱, SecurityAgent, UserNotificationCenter, LocalAuthenticationRemoteService, 키체인 접근, 암호 앱, 비밀번호 관리자, 시스템 설정 |
| 고위험 | 브라우저(번들의 `CFBundleURLSchemes` 에 http/https), iPhone 미러링, 메일·메시지 앱 |
| 그 밖 | 저위험 |

- 금지 목록은 코드 상수이다. 설정이나 환경 변수로 끄는 길을 만들지 않는다.
- 승인 저장 형식: `[[always]] bundle_id = "…", path = "…", approved_at = "…"`. 경로가 바뀐 같은 번들 ID 는 다시 묻는다.

## 사용자 통제

| 사건 | 처리 |
| --- | --- |
| 조작 대상 앱에 사용자 물리 입력 | 엔진이 감지 → 진행 중 동작 끊고 입력 놓기 → 이 대화의 `computer` 상태 `paused`. 이후 호출은 `paused`. Desktop 의 "재개" 를 사람이 눌러야 풀린다 |
| 다른 앱에 사용자 입력 | 무시 |
| Esc (조작 중에만) | 이 턴의 조작 정지. 이후 이 턴 호출은 `stopped_by_user`. 다음 턴에 다시 된다 |
| Desktop 멈춤 버튼 | 엔진 자식을 끝낸다. 상태 `paused` |
| 턴 끝 | Desktop 이 thread 의 턴 완료를 받으면 엔진에 `turn_ended{thread_id, turn_id}`. 엔진은 그 턴의 revision 과 앱 세션을 지우고 입력을 놓는다 |
| 화면 잠김, 화면 보호기, 다른 사용자 세션 | 진행 중 동작 끊기, 이후 `locked`. 풀어도 자동으로 다시 하지 않는다 |
| 설정 끄기 | 엔진 자식 종료, 이후 `not_allowed` |

- 물리 입력 감지(엔진): listen-only `CGEventTap`(HID 위치)에서 `kCGEventSourceUserData` 가 Akra 표식이 아닌 이벤트를 사용자 입력으로 센다.
  S0 P6 에서 입력 모니터링 권한이 필요하다고 나오면 `CGEventSourceCounterForEventType(kCGEventSourceStateHIDSystemState, …)` 차이로 본다.
  대상 앱 판정은 이벤트 시점의 맨 앞 앱 pid 또는 마우스 아래 창의 pid 이다.
- 조작 중 `IOPMAssertionCreateWithName(kIOPMAssertPreventUserIdleDisplaySleep)` 을 잡고 요청이 끝나면 놓는다. 사용자 활동 신고(잠금 미루기)는 하지 않는다.
- 잠금 감지: `CGSessionCopyCurrentDictionary` 의 잠김·콘솔 값, 분산 알림 `com.apple.screenIsLocked`/`Unlocked`.
- 엔진 수명: 첫 `computer_*` 호출 때 띄운다. 5분 동안 호출이 없으면 끝낸다. 자식이 죽으면 진행 중 호출은 `engine_exited` 로 끝난다.

## 기록

- `$AKRA_HOME/computer-use/actions.jsonl` 에 한 줄씩: 시각, thread, turn, 도구, 번들 ID, 결과 이름, 걸린 시간. 글, 값, 그림은 쓰지 않는다.
- 크기 상한 5 MiB, 넘으면 오래된 파일을 하나 돌린다.

## 작업 순서

1. 공유 타입과 도구 정의(`computerAgent.ts`, `tools.ts`)와 인자 검사. 단위 시험.
2. 엔진 자식 관리(`engine.ts`): spawn, `hello` 버전, 기한, 자식 종료. 가짜 엔진(fixture 스크립트)으로 시험.
3. 정책(`policy.ts`): 목록, 판정 순서, 저장. 단위 시험.
4. elicitation: 기존 Desktop 의 MCP elicitation 양식이 이 질문을 보이는지 확인하고 필요한 필드를 더한다.
5. `ComputerAgentService` 를 `browserAgentService` 의 호출 경로에 붙인다.
6. 엔진의 사용자 입력 감지, 잠금 감시, `turn_ended`, `stop`.
7. 턴 끝 연결: Desktop 세션이 턴 완료 알림에서 `turn_ended` 를 보낸다.
8. 실제 Desktop 에서 도구 호출을 손으로 재현한다(모델 턴 없이, 가짜 Gateway 또는 MCP 직접 호출).

## 시험

| 종류 | 내용 |
| --- | --- |
| 단위 | 묶음 `computer` 가 꺼져 있으면 도구 목록에 없음, 켜면 11개 |
| 단위 | 판정 순서: 설정 꺼짐, 원격 대화, 금지 각 항목, Akra 자신, 고위험에 "항상" 없음, `always` 저장 뒤 재시작해도 묻지 않음, 경로 바뀌면 다시 물음 |
| 단위(가짜 엔진) | `paused` 뒤 호출 거절, 재개 뒤 통과, Esc 뒤 같은 턴 거절·다음 턴 통과, 턴 끝에 `turn_ended` 전송, 자식 종료 → `engine_exited` |
| 단위(엔진) | 표식 있는 이벤트는 개입 아님, 표식 없는 대상 앱 이벤트는 개입, 다른 앱은 무시, 잠금 알림 → 진행 중 동작 중단 |
| e2e | Desktop e2e(가짜 Gateway)에서 설정 켜기 → 새 대화 등록에 `computer` 묶음이 들어감 |
| 수동 | 실제 Desktop 에서 TextEdit 승인 질문, 조작 중 사용자 키 입력 → 멈춤, Esc, 잠금 → `locked`, `pmset -g assertions` 에서 assertion 이 요청 뒤 풀림 |

## 함정

- 승인 질문과 실제 조작 사이에 앱이 바뀌는 길을 막는다. 판정 3단계의 경로를 엔진 요청에 그대로 넣는다.
- `paused` 상태는 대화마다 둔다. 한 대화의 멈춤이 다른 대화를 막지 않게 하되, 동시에 두 대화가 같은 앱을 조작하지 못하게 엔진에서 앱 단위 잠금을 둔다.
- 턴 끝을 놓치면 revision 이 다음 턴까지 남는다. 엔진도 revision 에 turn_id 를 같이 두고 다른 턴의 요청에서는 쓰지 않는다(S2 공통 순서 3).

## 완료 기준

- [ ] plan 42 §9 의 정책·멈춤 항목이 시험으로 확인된다.
- [ ] 금지 대상을 끄는 설정이나 환경 변수가 없다.
- [ ] 기록 파일에 글, 값, 그림이 없다.
