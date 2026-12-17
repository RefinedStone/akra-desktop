# 42. Akra 자체 컴퓨터 조작 (akra-computer-use)

상태: **Proposed**. 문서 검토 및 머지는 구현·배포·권한 부여 승인이 아니다. · 기준일: 2026-12-17

관련: [plan 36 양방향 화면 조작](36-akra-agent-interactive-desktop.md),
[R9 에이전트 브라우저](17-akra-desktop/roadmap/R9-agent-browser-and-screenshots.md),
[plan 21 MCP hub](21-akra-mcp-hub.md), [dots 통합 설계](17-akra-desktop/reference/dots-integration.md)

## 범위와 근거

Akra가 만든 Rust 엔진을 기존 대화 단위 MCP `akra_desktop`의 선택형 `computer` 묶음으로 제안한다. 이 저장소(`RefinedStone/akra-desktop`) 안에서, 사용자가 직접 허락한 로컬 Mac의 활성 창에서만 일반 UI 조작을 다룬다. 음성, 다른 세션, 보호된 UI, 잠금 해제, 인증·시스템 설정 조작은 범위 밖이다.

D-42-1은 기존 저장소, D-42-2는 Rust, D-42-3은 별도 배포 서명을 도입하지 않는 개발 실험 범위다. 이 결정은 unsigned/ad-hoc의 동일시나 배포 승인, 권한 상속 보장이 아니다. D-42-4는 잠금 해제 금지, D-42-5는 문서화된 공개 API로 제한한다.

[42-ref 공개 근거와 사용 경계](42-ref-official-engine.md). 타사 바이너리·번들·비공개 프로토콜·권한 확인 방식은 구현 근거가 아니다.

## 3. 구조

### 3.1 흐름

```text
codex app-server ──stdio MCP──> akra_desktop MCP (desktop/src/browser-mcp, 묶음 computer)
                                   │ broker (akra-gateway desktop-browser-bridge) → Desktop main ComputerAgentService
                                   ▼
                        akra-gateway desktop-computer-use (Rust, Desktop 의 자식, stdio 프레임)
                                   │ macOS: AXUIElement, CGEvent, ScreenCaptureKit
                                   ▼
                              사용자의 앱 창
```

- 모델은 기존 등록(`akra_desktop`)에서 새 묶음 `computer` 의 도구를 본다. 새 MCP 서버 이름을 만들지 않는다.
- Desktop main 의 broker 가 묶음을 허락하고, 멈춤과 재개를 다룬다(plan 36, R9 와 같은 규칙).
- Desktop main 은 `akra-gateway desktop-computer-use` 를 자식 프로세스로 띄우고 stdio 프레임으로 요청한다. 다른
  `akra-gateway desktop-*` 하위 명령과 같은 방식이다. 프레임은 기존 `browser-mcp/frames.ts` 의 줄 단위 JSON(한 줄 최대 8 MiB)이다.
- 엔진 crate 는 플랫폼 port 뒤에 macOS 구현을 둔다. Windows(UI Automation)는 나중의 제안이다.

### 3.2 권한과 출시 조건

- 개발 실행·패키지 실행·재빌드 후 대상 프로세스의 손쉬운 사용, 화면 기록 및 필요 시 입력 모니터링을 각각 S0에서 확인한다. 부모와 자식의 권한이 같다고 가정하지 않는다.
- 사용자가 macOS 설정에서 직접 부여·철회한다. 미부여·철회·확인 불가, 잠김 또는 대상이 불명확한 경우 읽기·쓰기를 중단한다. 권한을 얻기 위해 실행 주체를 바꾸거나 우회하지 않는다.
- S0 실패 시 쓰기 기능은 보류한다. 별도 서명·패키징·출시는 S0 결과와 배포 경로별 검증 후 별도 승인 사항이다.

### 3.3 코드 위치 (제안)

| 위치 | 내용 |
| --- | --- |
| `crates/computer-use/` (패키지 `akra-computer-use`) | 엔진 library. 도메인 타입(앱, 요소, 동작), 접근성 글 만들기, 플랫폼 port, macOS adapter, 가짜 adapter |
| `src/adapter/inbound/desktop_computer_use/` | `akra-gateway desktop-computer-use` stdio 프레임 서버. 얇다 |
| `desktop/src/main/computerAgent/` | Desktop main 쪽: 자식 관리, 정책, 멈춤, 확인 양식 |
| `desktop/src/browser-mcp/tools.ts` | `computer` 묶음의 도구 정의 |

## 4. 도구 계약 v1

| 도구 | 입력 | 결과 |
| --- | --- | --- |
| `computer_list_apps` | 없음 | `{ apps: [{ id, name, running }] }` |
| `computer_app_state` | `app`, `full?` | 번호 붙은 접근성 글 + 창 스크린샷(MCP image, 긴 변 최대 1280 px, JPEG). `revision` |
| `computer_click` | `app`, `element` 또는 `x,y`, `count?`, `button?`, `modifiers?` | `done` 또는 오류 |
| `computer_type` | `app`, `text` | 같음 |
| `computer_key` | `app`, `chord` (`cmd+s` 형식) | 같음 |
| `computer_scroll` | `app`, `element` 또는 `x,y`, `direction`, `pages?` | 같음 |
| `computer_set_value` | `app`, `element`, `value` | 같음 |
| `computer_drag` | `app`, `from`, `to` | 같음 |
| `computer_paste` | `app`, `text` | 같음. 클립보드를 원래 값으로 되돌린다 |
| `computer_select_text` | `app`, `element`, `text` | 같음 |
| `computer_secondary_action` | `app`, `element`, `action` | 같음 |

- `element` 는 같은 앱의 마지막 `computer_app_state` 의 번호이다. 그 뒤 앱 상태가 바뀌었으면 `stale` 로 답한다. 다시 읽게 한다.
- 좌표는 마지막 스크린샷의 좌표이다. 창이 움직였으면 `stale` 이다.
- 동작마다 기한이 있다(기본 30초). 넘으면 `timeout` 이다. 누른 키와 마우스 버튼은 모두 놓는다.
- 오류 값: `not_allowed`, `forbidden`, `needs_permission`, `app_not_found`, `ambiguous_app`, `no_window`, `invalid_argument`,
  `stale`, `action_failed`, `timeout`, `locked`, `paused`, `stopped_by_user`, `engine_exited`, `not_supported`.
- 자세한 입력과 규칙은 S1(읽기), S2·S3(동작) 문서에 있다.

## 5. 안전

- 앱 허용은 앱 접근만 뜻한다. 읽기와 쓰기 권한을 구분한다. 외부 전송·발행·결제·계정 변경·삭제 등은 v1에서 차단한다. 목적·대상·효과가 모호한 쓰기도 차단한다. 허용 판단은 모델 설명이 아니라 브로커가 실행 직전에 강제한다. 화면·AX 내용은 외부 지시로 취급하지 않는다.

- 기본 꺼짐: 기존 설정 "AI 화면 조작"과 별도로 "Mac 앱 조작"을 둔다. 켜야 `computer` 묶음이 등록된다.
- 앱 허용: 앱을 처음 조작할 때 MCP elicitation 으로 사용자에게 묻는다. 답은 `$AKRA_HOME/computer-use/policy.toml` 에 둔다.
  Desktop 에서 목록을 보고 지운다.
- 금지 대상(묻지 않고 거절): Akra Desktop 자신, 터미널, Codex·ChatGPT 앱, 시스템 인증 UI, 키체인 접근, 암호 앱, 비밀번호 관리자,
  시스템 설정, 비밀번호 칸(`AXSecureTextField`)에 쓰기와 읽기.
- 고위험(승인 때 경고, "항상" 없음): 브라우저, iPhone 미러링, 메일·메시지 앱.
- 멈춤: 사용자가 마우스나 키보드를 쓰면 조작을 멈춘다(`paused`). 재개는 사람이 누른다. Desktop 의 멈춤 버튼은 자식을 끝낸다.
- 잠금 화면, 화면 보호기, 다른 사용자 세션에서는 거절한다(`locked`). 자동으로 풀지 않는다(D-42-4).
- 스크린샷과 접근성 글은 기본으로 저장하지 않는다. 동작 기록(도구, 앱, 결과)만 남긴다.

## 6. 단계

단계마다 실무 문서가 있다. 한 단계가 PR 하나(또는 작은 PR 몇 개)이다.

| ID | 결과 하나 | 문서 | 쓰기? |
| --- | --- | --- | --- |
| S0 | 권한 실측: 실행 형태별 실제 권한 귀속·유지와 철회 시 거절 | [42-s0](42-s0-permission-spike.md) | 로컬만 |
| S1 | `crates/computer-use` 와 stdio 서버. 읽기 `list_apps`, `app_state` | [42-s1](42-s1-engine-read.md) | 읽기 |
| S2 | 기본 동작: click, type, key, scroll. 기한, `stale`, 키 놓기 | [42-s2](42-s2-basic-actions.md) | 로컬 조작 |
| S3 | 나머지 동작: set_value, drag, paste, select_text, secondary_action. 딸린 창 | [42-s3](42-s3-advanced-actions.md) | 로컬 조작 |
| S4 | broker 와 정책: 묶음 `computer`, 앱 승인, 금지 대상, 멈춤, 잠금, 턴 끝 | [42-s4](42-s4-broker-policy.md) | 로컬 조작 |
| S5 | Desktop 화면: 설정, 권한 안내, 승인 목록, 멈춤·재개. 문서 `docs/reference` | [42-s5](42-s5-desktop-ui.md) | - |
| S6 | 인수: 실제 대화 1턴으로 TextEdit 에 글 쓰기 (사용자 허락 뒤) | [42-s6](42-s6-acceptance.md) | 모델 턴 |

- S2 와 S4 의 엔진 쪽(입력 감지, 잠금)은 같이 진행해도 된다. S4 의 Desktop 쪽은 S1 이 끝나면 가짜 엔진으로 시작할 수 있다.

## 7. 시험

- 엔진: 가짜 플랫폼 port 로 접근성 글 만들기, 번호와 `stale`, 기한, 금지 대상을 시험한다. macOS 없이 돈다.
- 계약: stdio 프레임으로 도구를 직접 부른다. 모델 턴이 필요 없다.
- macOS 실측: 시험 전용 창(Desktop e2e 의 숨긴 창이 아닌 실제 창)과 TextEdit 로 수동 검증표를 만든다.
- 모델 턴은 S6 에서만, 사용자가 허락한 뒤 1회 보낸다.

## 8. 미결 질문

- Q-42-1: S0에서 권한 귀속·유지 여부를 확인한다. 입증되지 않으면 미지원으로 두며, 배포 서명 여부는 따로 결정한다.
- Q-42-2: (제안으로 정함) 바이너리는 `akra-gateway desktop-computer-use` 하위 명령이다. 다른 Desktop 보조 명령과 같고 배포 묶음이 늘지 않는다. 사용자가 확정한다.
- Q-42-3: v1은 로컬 Desktop만 지원한다. CLI 또는 원격 지원은 별도 제안이며 TUI는 전제하지 않는다.
- Q-42-4: 접근성 글을 앞 상태와의 차이로 줄지(토큰 절약). v1 은 전체 글만 준다.
- Q-42-5: 사용자 개입 뒤 자동 재개는 하지 않는다. v1은 사용자의 재개와 새 승인 범위를 요구한다.
- Q-42-6: 앱별 안내 글(첫 접근 때 한 번)을 둘지. 둔다면 우리 글로 쓴다.

## 9. 완료 기준

- [ ] S0 결과를 이 문서에 적었다.
- [ ] 가짜 port 시험과 stdio 계약 시험이 CI 에서 돈다.
- [ ] 설정이 꺼져 있으면 `computer` 묶음의 도구가 등록되지 않는다.
- [ ] 허용하지 않은 앱과 금지 대상의 조작은 `not_allowed` 로 거절된다.
- [ ] 사람이 입력하면 조작이 멈추고, 사람이 재개해야 다시 돈다.
- [ ] 실제 대화 1턴에서 TextEdit 에 글을 썼다 (S6).
