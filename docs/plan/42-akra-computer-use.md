# 42. Akra 자체 컴퓨터 조작 (akra-computer-use)

상태: **Proposed**. 현재 제품 동작을 설명하지 않는다. · 기준일: 2026-12-15 (Asia/Seoul) ·
기준 커밋: `23b34d54d` (`origin/dev`) · 근거 앱: 공식 ChatGPT(Codex) 데스크톱 `26.1212.21740`,
Computer Use 플러그인 `1.0.1002518` ·
관련: [plan 36 양방향 화면 조작](36-akra-agent-interactive-desktop.md),
[R9 에이전트 브라우저](17-akra-desktop/roadmap/R9-agent-browser-and-screenshots.md),
[plan 21 MCP hub](21-akra-mcp-hub.md), [dots 통합 설계](17-akra-desktop/reference/dots-integration.md)

## 한 줄 요약

Akra 대화의 모델이 사용자의 Mac 앱을 읽고 조작한다. 엔진은 Akra 가 Rust 로 직접 만든다. 공식 앱의 엔진과 코드는 쓰지
않는다. 공식 앱은 도구의 모양과 안전 장치의 종류를 정하는 참고로만 쓴다. 도구는 기존 대화 단위 MCP `akra_desktop` 의
새 묶음 `computer` 로 낸다.

## 1. 사용자 요청과 결정 (2026-12-15)

- 공식 앱의 새 기능 Skydive(음성과 화면으로 Mac 을 조작하는 동반 앱)를 분석했다. 사용자는 이 기능을 Akra 에 붙이기를 원한다.
- 공식 앱 구현을 그대로 부르는 길은 막혀 있다(§2.3). 사용자의 방향: akra-tunnel 처럼 인터페이스와 로컬 파일을 보고
  Akra 에 맞는 자체 바이너리로 구현한다.
- 결정 D-42-1: 코드는 akra-ade 저장소 안에 둔다. 별도 저장소를 만들지 않는다.
- 결정 D-42-2: 엔진은 Rust 로 만든다.
- 결정 D-42-3: 서명하지 않는다. 그래서 별도 서비스 앱을 두지 않는다(§3.2).
- 범위 밖: Skydive 의 음성(실시간 세션)과 메뉴 막대 dot. 필요하면 다른 계획에서 공식 Realtime API 로 다룬다.
- 결정 D-42-4: 잠긴 Mac 을 푸는 기능은 만들지 않는다. 공식 엔진은 시스템 인증 플러그인으로 이 일을 한다([42-ref](42-ref-official-engine.md) §7.3).
- 결정 D-42-5: 공개 API 만 쓴다. 공식 엔진의 비공개 API(뒤 창 포커스 조작, 일괄 AX 조회, WindowServer 캡처)는 따라 하지 않는다.

## 2. 근거 조사 (공식 앱, 2026-12-15)

### 2.1 층 나누기

| 층 | 공식 앱 | 읽을 수 있는 것 |
| --- | --- | --- |
| 모델 쪽 도구 | MCP 서버(Codex 플러그인)가 Node 런타임 안에서 JS API 를 낸다 | 도구 목록, 입력 타입, API 문서 |
| 클라이언트 → 서비스 | Unix 소켓, 4바이트 little-endian 길이 + UTF-8 JSON-RPC 2.0, 한 프레임 최대 8 MiB, API 버전 확인(`ping`) | 규약 전체 |
| 엔진 | 서명된 Swift 서비스 앱. 접근성 트리, 창 캡처, 입력 주입, 앱 허용 정책, 잠금 화면 감시 | 컴파일물만 있다 |
| 음성 | Skydive(Swift). 비공개 실시간 서버 | 거의 없다 |

### 2.2 도구의 모양 (참고)

- 창 단위 API: 앱 목록, 앱 상태 읽기(스크린샷 + 접근성 글), 클릭, 키, 글자 입력, 스크롤, 값 바꾸기, 끌기, 붙여넣기,
  글자 선택, 보조 동작.
- 요소는 마지막 앱 상태 글의 번호(`element_index`)나 창 스크린샷 좌표로 고른다.
- 앱 상태 글은 처음에는 전체 트리이고, 그 뒤에는 앞 트리와의 차이를 줄 수 있다.
- 동작 요청마다 기한(deadline)과 대화·턴 메타데이터를 같이 보낸다.

### 2.3 공식 엔진을 직접 부를 수 없는 이유

- 서비스가 접속한 프로세스의 audit token 과 서명 팀 ID 를 확인한다. 서명이 다른 클라이언트의 `ping` 은 응답 없이 끊긴다
  (2026-12-15, 로컬 1회 확인).
- 이 확인을 우회하지 않는다. 그래서 엔진을 Akra 가 직접 만든다.

### 2.4 바이너리 수준 분석

- 엔진 바이너리의 Swift 심볼과 메타데이터, 앱 안의 JS·문서를 읽은 결과는 [42-ref 공식 엔진의 동작](42-ref-official-engine.md) 에 우리 글로 정리했다.

### 2.5 공개 저장소의 경계

- 공식 앱의 코드, 모델 지시문, 문서 글을 옮기지 않는다. 도구의 의미만 우리 글로 쓴다.
- 비공개 경로와 바이너리 분석의 상세는 이 문서에 더 넣지 않는다.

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

### 3.2 서명 없이 권한 받기

- macOS 는 접근성 권한과 화면 기록 권한을 "책임 프로세스"에 준다. Desktop 이 띄운 자식은 Desktop 앱의 권한을 쓴다.
- 그래서 별도 서비스 앱을 두지 않는다. 사용자는 Akra Desktop(개발 실행이면 Electron 또는 터미널)에 권한을 준다.
- 서명하지 않은 빌드는 다시 빌드하면 권한을 잃을 수 있다. S0 에서 실제로 확인한다.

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

- 기본 꺼짐: 기존 설정 "AI 화면 조작"과 별도로 "Mac 앱 조작"을 둔다. 켜야 `computer` 묶음이 등록된다.
- 앱 허용: 앱을 처음 조작할 때 MCP elicitation 으로 사용자에게 묻는다. 답은 `$AKRA_HOME/computer-use/policy.toml` 에 둔다.
  Desktop 에서 목록을 보고 지운다.
- 금지 대상(묻지 않고 거절): Akra Desktop 자신, 터미널, Codex·ChatGPT 앱, 시스템 인증 UI, 키체인 접근, 암호 앱, 비밀번호 관리자,
  시스템 설정, 비밀번호 칸(`AXSecureTextField`)에 쓰기와 읽기. 공식 엔진보다 엄격하다(공식은 비밀번호 관리자를 고위험으로만 둔다).
- 고위험(승인 때 경고, "항상" 없음): 브라우저, iPhone 미러링, 메일·메시지 앱.
- 멈춤: 사용자가 마우스나 키보드를 쓰면 조작을 멈춘다(`paused`). 재개는 사람이 누른다. Desktop 의 멈춤 버튼은 자식을 끝낸다.
- 잠금 화면, 화면 보호기, 다른 사용자 세션에서는 거절한다(`locked`). 자동으로 풀지 않는다(D-42-4).
- 스크린샷과 접근성 글은 기본으로 저장하지 않는다. 동작 기록(도구, 앱, 결과)만 남긴다.

## 6. 단계

단계마다 실무 문서가 있다. 한 단계가 PR 하나(또는 작은 PR 몇 개)이다.

| ID | 결과 하나 | 문서 | 쓰기? |
| --- | --- | --- | --- |
| S0 | 권한 실측: 서명 없는 자식이 Desktop(개발 실행, 패키지 실행)의 권한을 쓰는지, 다시 빌드하면 권한을 잃는지 | [42-s0](42-s0-permission-spike.md) | 로컬만 |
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

- Q-42-1: S0 결과에 따라 권한의 주인을 정한다. 다시 빌드할 때마다 권한을 잃으면 개발용 고정 서명(로컬 자체 인증서)을 쓸지.
- Q-42-2: (제안으로 정함) 바이너리는 `akra-gateway desktop-computer-use` 하위 명령이다. 다른 Desktop 보조 명령과 같고 배포 묶음이 늘지 않는다. 사용자가 확정한다.
- Q-42-3: Desktop 없이 TUI/CLI 대화에서도 쓰게 할지. 그러면 broker 를 Gateway 로 옮겨야 한다.
- Q-42-4: 접근성 글을 앞 상태와의 차이로 줄지(토큰 절약). v1 은 전체 글만 준다. 공식 엔진의 차이 방식은 42-ref §2.4.
- Q-42-5: 사용자 개입 뒤 공식처럼 모델이 다시 읽고 계속하게 할지. v1 은 사람이 재개한다.
- Q-42-6: 앱별 안내 글(첫 접근 때 한 번)을 둘지. 둔다면 우리 글로 쓴다.

## 9. 완료 기준

- [ ] S0 결과를 이 문서에 적었다.
- [ ] 가짜 port 시험과 stdio 계약 시험이 CI 에서 돈다.
- [ ] 설정이 꺼져 있으면 `computer` 묶음의 도구가 등록되지 않는다.
- [ ] 허용하지 않은 앱과 금지 대상의 조작은 `not_allowed` 로 거절된다.
- [ ] 사람이 입력하면 조작이 멈추고, 사람이 재개해야 다시 돈다.
- [ ] 실제 대화 1턴에서 TextEdit 에 글을 썼다 (S6).
