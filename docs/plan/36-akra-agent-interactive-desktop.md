# 36. 에이전트 양방향 화면 조작 (interactive Desktop)

상태: **Proposed**. 현재 제품 동작을 설명하지 않는다. · 기준일: 2026-12-03 (Asia/Seoul) ·
기준 커밋: `b3e663e7` (`origin/dev`) ·
관련: [plan 17 Akra Desktop](17-akra-desktop/README.md),
[R9 에이전트 브라우저](17-akra-desktop/roadmap/R9-agent-browser-and-screenshots.md),
[plan 18 kernel](18-akra-kernel-architecture.md), [plan 20 관찰-제안](20-akra-observe-and-offer.md),
[plan 26 Desktop 사용성](26-akra-desktop-usability.md), [plan 34 확장 통합 규약](34-akra-extension-unified-protocol.md),
[Herdr 조사](../competitive/herdr/README.md)

## 한 줄 요약

대화 중인 모델이 Desktop 화면을 읽고, 열고, 입력 칸을 채우고, 사용자에게 묻고, 카드를 그린다. 사용자의 화면 동작은
타입 있는 값으로 모델에 돌아간다. 모델이 바로 하는 일은 창 안에서 끝나는 일뿐이다. 창 밖으로 나가는 일은 사람이
누른다. 승인과 정책 화면은 모델이 보지도 다루지도 못한다.

## 1. 사용자가 원하는 것 (요청 2026-12-03)

- Herdr 처럼 LLM 이 양방향 인터랙티브 화면까지 조작한다.
- Herdr 보다 세밀하게 한다. 실시간 상호작용 수준이다. 예: 창의 입력 칸을 모델이 채운다.

이 문서는 "양방향"을 네 방향으로 읽는다.

1. **모델 → 화면.** 패널을 열고, 칸을 채우고, 버튼을 준비한다.
2. **화면 → 모델.** 모델이 화면 상태를 읽고, 사용자의 동작을 사건으로 받는다.
3. **모델 → 사용자.** 모델이 폼으로 묻고, 카드와 표를 그린다.
4. **사용자 → 모델.** 사용자의 답, 버튼, "보는 것"이 모델에 간다.

## 2. 현재 상태 (`b3e663e7`)

| 능력 | 상태 | 근거 |
| --- | --- | --- |
| 모델 → kernel 명령 | 있음 | `akra kernel … --json`, 생성 skill `akra-kernel` |
| 모델 → 확장 operation | 있음. actor 와 `agent` 정책은 없음 (plan 34 X3) | `akra extensions call`, `src/domain/kernel_extension.rs` |
| 모델 → 브라우저 패널의 웹 페이지 | 있음. 도구 16개 | `desktop/src/browser-mcp/`, `src/adapter/inbound/desktop_browser_bridge/` |
| 모델 → 사용자 폼 | Desktop 대화만 있음 (#2836). kernel 이 낸 대화는 거절 | `ServerRequestForms.tsx`, `src/adapter/outbound/app_server/connection.rs` |
| 명령 표 | 있음 (24개, #2840). 밖에서 부를 길이 없고 토글 위주 | `desktop/src/shared/commands.ts` |
| 답변 안의 버튼 | 1종 (`akra-storage:` 링크) | `desktop/src/renderer/conversation/Markdown.tsx` |
| 모델이 화면 상태를 읽기 | 없음 | 패널과 선택은 renderer 메모리에만 있다 (`session/uiStore.ts`) |
| 모델이 입력 칸을 채우기 | 없음 | renderer 에 `input` 65, `textarea` 17, `select` 31 개가 있다. 공통 입력 컴포넌트는 없다 |
| 모델이 그리는 카드, 표, 버튼 | 없음 | 대화의 `mcpToolCall` 은 단계 줄로만 보인다 |
| 사용자 화면 동작 → 모델 | 입력창 초안과 첨부만 | 저장 공간 공유, Notion 넘기기, 파일·행 첨부 (#2826) |
| kernel 이 Desktop 사용자 턴을 관찰 | 실패와 승인만 (#2818) | `observed_turn_ended` |

화면의 조작 요소는 성질이 다르다. 이 차이가 §5.3 의 규칙을 정한다.

| 성질 | 예 |
| --- | --- |
| 칸이 바뀌면 스스로 요청을 보낸다 | 이슈 초안: 300ms 뒤 `akra/issue/preview` (`work/IssueDraftPanel.tsx`) |
| 입력 뒤에 검색 요청을 보낸다 | 입력창의 `@` 파일 언급 (`conversation/Composer.tsx` 의 `searchFiles`) |
| 민감 입력 경로이다 | 이슈 초안: "로컬 글은 이 컴포넌트의 상태에만 있다" (같은 파일의 머리말) |
| 고르면 바로 적용된다 | 승인 정책과 sandbox (`conversation/NextTurnSettings.tsx`), 이슈 수집 모드 (`kernel/IssuePanel.tsx`), 자율 수준 (`kernel/IssueAutonomyControl.tsx`), 브라우저 프리셋 이동 (`browser/BrowserPanel.tsx`) |
| 고르면 다른 칸의 저장하지 않은 값이 바뀐다 | 작업 편집기의 "기존 작업 열기" (`kernel/TaskEditor.tsx`) |
| 승인과 확인이 여러 곳에 있다 | `ApprovalPrompt.tsx`, `McpWriteApprovals.tsx`, `IssueDecisionCards.tsx`, 이슈 초안의 게시 승인, "넓은 권한 적용 확인", 기준 면제 확인 (`kernel/TaskCriterionWaiverView.tsx`) |

## 3. Herdr 와의 차이

Herdr 의 값은 공식 문서(0.9.5)에서 읽었다. 저장소의 조사는 설치 앱 0.1.16 이다 (§11).

| 수준 | Herdr | Akra 지금 | 이 계획 |
| --- | --- | --- | --- |
| 명령으로 화면 바꾸기 | `pane.split`, `tab.focus`, `layout.apply` | 없음 | AU3 |
| 화면 상태 읽기 | `session.snapshot`, `pane read` | 없음 | AU3, AU4 |
| 입력 넣기 | `pane.send_text` (터미널 글자) | 브라우저 패널만 | AU5: 이름 있는 칸, 값 검사, 되돌리기 |
| 사건 받기 | `events.subscribe`, `events.wait` | 없음 | AU7 |
| 사용자에게 폼으로 묻기 | 없음 | Desktop 대화의 서버 요청 폼 | AU8 |
| 모델이 그리는 화면 | plugin pane (명령 실행) | 없음 | AU9: 선언형 view |
| 호출 권한 | 명시 없음 | 승인과 확인 흐름 | §4, §5.3, §5.5 |

## 4. 원칙

1. **허용한 요소만.** 모델은 `data-agent-*` 속성이 있는 요소만 보고 다룬다. 속성을 붙일 수 있는 파일은 허용 목록에
   있다. 기본은 "없음"이다.
2. **모델이 바로 하는 일은 창 안에서 끝난다.** 요청을 보내거나, 설정을 적용하거나, 다른 칸의 값을 버리는 조작은
   사람이 누른다.
3. **승인과 정책은 사람만.** 승인, 확인, 권한, 자격 증명, 정책, 민감 입력 경로는 허용 목록에 넣지 못한다.
4. **사용자가 먼저다.** 사용자가 고치는 칸은 모델이 덮지 못한다. 모델은 스레드와 본문 보기를 바꾸지 못한다.
5. **기록은 Codex 가 가진다.** 모델의 조작은 대화의 MCP 도구 호출 항목으로 남는다. 사용자의 답은 사용자 메시지로
   남는다. Desktop 은 답의 상태를 따로 저장하지 않는다.
6. **화면 사건은 턴을 시작하지 않는다.** 턴을 시작하는 것은 사용자의 누름뿐이다. 모델 사용량을 지키는 이 계획의
   규칙이다.
7. **모델이 아는 말을 쓴다.** snapshot 이라는 말과 글 트리 모양은 R9 를 따른다. 요소 이름은 R9 와 다르게 고정이다.

## 5. 설계

### 5.1 통로: 스레드별 MCP 서버

브라우저 에이전트의 구조를 쓴다: stdio MCP 서버, 스레드에 묶인 토큰, 비공개 IPC 의 broker, Desktop main.
새 프로토콜 계열은 만들지 않는다. 그러나 지금 코드는 브라우저 전용이라서 아래를 바꿔야 한다.

```text
codex 엔진 (스레드 T)
   | MCP 도구 호출 (stdio)
   v
MCP 서버               desktop/src/browser-mcp/. 등록 하나가 도구 묶음(browser, ui)을 가진다
   | 로컬 IPC + 스레드에 묶인 토큰
   v
broker                 akra-gateway desktop-browser-bridge
   v
Desktop main           ui_* 를 새 UI 서비스로 보낸다. 예산을 여기서 센다
   v
renderer               수집기, 채우기, 사건, 폼, view
```

| 지금 | 바꿀 것 |
| --- | --- |
| broker 는 스레드당 등록 1개만 받는다 (`thread_owned`) | 등록 하나가 도구 묶음을 가진다. 브라우저 대화도 프로세스가 하나이다 |
| broker 와 MCP 서버의 도구 검사가 `browser_*` 고정이다 | 묶음마다 도구 표를 둔다. 서버 이름과 환경 변수 이름을 일반화한다 |
| MCP 서버의 입력 검사에 object 타입이 없다. 글은 32,768자까지이다 | `schema` 와 `view` 를 위한 object 검사와 크기 한도를 더한다. 글 한도는 그대로 쓴다 |
| main 의 서비스는 브라우저 패널이 보일 때만 등록한다 | UI 묶음은 패널과 무관하게 등록한다. 대상은 스레드 T 를 보이는 창이다 |
| main 에서 renderer 로 가는 호출 통로가 없다 | IPC 하나를 더한다 |
| 등록당 대기 호출 1개, 호출 기한 60초 | 그대로 쓴다. 모든 `ui_*` 는 바로 답한다. `ui_wait` 는 10초까지이다 |
| `thread/resume` 은 `config` 를 보내지 않는다 | 다시 연 대화에도 등록한다 (§11 의 확인이 먼저이다) |

- 같은 스레드를 여러 창이 보이면 마지막으로 포커스한 창이 대상이다. 보이는 창이 없으면 `not_visible` 이다.
- #3166 후속: 설정을 켜고 기존 로컬 대화를 다시 열면 main이 대화별 등록을 원자적으로 얻거나 만든 뒤
  `thread/resume.config`에 같은 MCP session file을 준다. 각 창은 별도의 claim을 가지고 resume 성공 후 확정한다.
  실패·오래된 응답·설정 전환·창 닫기는 해당 claim만 놓는다. 마지막 보유 창이 닫히면 등록을 회수한다.
  원격 대화는 쓰기를 허용해도 이 로컬 MCP를 받지 않는다. 등록을 준비하지 못해도 일반 대화 열기는 계속한다.
- 기존 browser+ui 등록은 재사용하며 browser 권한은 원래 창에 남는다. 그 창이 닫혀도 다른 창의 UI claim은 유지한다.
  browser-only 등록의 묶음을 실행 중에 바꾸거나 종료된 broker를 자동 재시작하지 않는다.
  설정 변경은 미확정 등록을 무효화하고, 기존 등록과 대화별 OFF 값은 유지한다.
  대화별 OFF는 등록과 별도로 main의 수명 동안 유지한다. 마지막 창이 닫혀 등록을 회수한 뒤에도
  다시 연 대화의 OFF 버튼은 남으며, 사람이 켜기를 누르면 다시 resume하여 등록한다.
- 새 대화의 prepare와 bind 사이에는 원본 등록의 thread ID가 아직 없다. 이때 다른 창의 resume은
  새 등록 생성만 보류하고 본문을 정상적으로 연다. 원본 bind가 끝난 뒤 다시 열면 같은 등록을 얻는다.
  이미 대화에 묶인 등록의 재사용은 이 대기 중에도 허용한다.

비교한 방법:

| 방법 | 버린 이유 |
| --- | --- |
| 확장 호스트 (`akra.desktop` 확장) 경유 | plan 34 X3 을 기다려야 한다. 칸 채우기는 창 안의 일이라 kernel 의 결정이 없다 |
| CLI + skill 만 | 대화 안의 view 를 실을 수 없다. 스레드에 묶인 신원이 없다 |
| dynamic tools | 실험 API 이다 (P-07) |
| 자기 창에 CDP 를 붙여 클릭과 키 입력 | 사용자의 동작과 구분되지 않는다. 승인 버튼을 막는 일이 걸러 내기에 달린다 |
| MCP elicitation 으로 묻기 | 답이 올 때까지 도구 호출이 열려 있다. codex 의 시간 제한에 달린다 (§11). 이 계획의 묻기는 바로 답한다 (§5.7) |

### 5.2 도구

| 도구 | 입력 | 답 |
| --- | --- | --- |
| `ui_snapshot` | `{surface?}` | 창 한 줄과 허용한 요소의 글 트리 |
| `ui_open` | `{target}` (`akra:` 참조, §5.8) | 연 위치, 또는 `needs_user`, 거절 이유 |
| `ui_fill` | `{field, value, expected?, mode?}` | `done`, 또는 `stale`, `user_editing`, `armed`, `denied` |
| `ui_invoke` | `{action}` | `done` (`local`), `awaiting_user` (`commit`), `denied` |
| `ui_wait` | `{after, timeout_ms ≤ 10000}` | 사건 목록, `cursor`, `resync` |
| `ui_ask` | `{message, schema}` | `{ask_id}`. 답은 사용자 메시지로 온다 |
| `ui_present` | `{view}` | `{view_id}`. 버튼의 답은 사용자 메시지로 온다 |

### 5.3 요소 규약과 허용 규칙

- `data-agent-surface="task-editor"`: 이름 공간. `data-agent-field="title"`: 칸. `data-agent-action="save"`: 버튼.
  요소 이름은 `task-editor/title` 이다. 반복 행은 `data-agent-key` 를 더한다. 이름은 고정이다.
- 라벨은 `aria-label`, `<label>`, `placeholder` 순서로 읽는다.
- snapshot 에 나오는 것은 창 한 줄과 허용한 요소의 이름, 종류, 라벨, 값뿐이다. 그 밖의 화면 글은 나오지 않는다.

칸에 속성을 붙일 수 있는 조건 (모두 만족해야 한다):

1. 값이 바뀌어도 요청이 나가지 않는다. 자동 미리 보기, 자동 저장, 입력 뒤 검색이 없다.
2. 값이 바뀌어도 설정이 적용되지 않고 화면이 이동하지 않는다.
3. 값이 바뀌어도 다른 칸의 저장하지 않은 값이 바뀌지 않는다.
4. 승인, 확인, 권한, 자격 증명, 정책 화면이 아니다. 민감 입력 경로가 아니다.
5. 확장 패널이 아니다. 확장의 자료는 plan 34 의 grant 로만 모델에 간다.

1 – 3 에 걸리는 조작은 `commit` 버튼으로만 표시할 수 있다 (§5.5). 4 – 5 에 걸리는 화면은 표시할 수 없다.

막는 방법은 두 겹이다.

- **허용 목록 시험.** `data-agent-` 는 목록 파일에 적힌 소스 파일에만 있을 수 있다. 목록에 파일을 더하는 일은 리뷰를
  받는 변경이다. 리뷰는 위의 조건을 칸마다 확인한다.
- **실행 중 검사.** `data-agent-deny` 가 있는 조상 아래의 요소는 수집하지 않고, 채우기와 누르기도 거절한다. 입력창
  안의 다음 턴 설정처럼 허용한 파일 안에 금지 구역이 있을 때 쓴다.

`input[type=password]` 와 파일 입력은 속성이 있어도 값을 내보내지 않고 채우기를 거절한다.

snapshot 의 모양:

```text
window view=thread thread=<id> panel=kernel
surface task-editor
  field title [text] "로그인 실패 시 재시도"
  field detail [textarea] 1,204 chars
  action save [commit]
```

### 5.4 채우기

- 요소의 종류에 맞는 사건을 보낸다: 글 `input` 과 `textarea` 는 값 setter 와 `input`, `select` 는 `change`,
  checkbox 와 radio 는 `click`. React 의 `onChange` 가 사용자 입력과 같은 길로 상태를 바꾼다.
- `expected` 는 모델이 마지막으로 읽은 값이다. 지금 값과 다르면 `stale` 과 지금 값을 돌려준다. 값을 견주므로 코드가
  바꾼 값도 잡는다.
- 칸에 포커스가 있고 사용자의 마지막 입력이 1.5초 안이면 `user_editing` 으로 거절한다.
- 채운 칸은 "AI 입력" 표시와 "되돌리기"를 가진다. 사용자가 고치면 표시가 없어진다.
- `mode` 는 `replace` (기본) 와 `append` 이다. 긴 글은 `append` 로 나눠 넣는다. 한 번의 글은 32,768자까지이다.
- 읽은 값과 채운 값은 도구 호출 항목으로 대화 기록에 남는다. 켜는 화면이 이것을 말한다 (§5.9).

### 5.5 누르기

버튼은 `data-agent-class` 가 있어야 보인다.

| class | 뜻 | 예 | 모델이 부르면 |
| --- | --- | --- | --- |
| `local` | 창 안에서 끝난다. 요청이 없다 | 탭 전환, 펼치기, 패널 안의 위치 이동 | 바로 실행한다 |
| `commit` | 요청을 보내거나, 설정을 적용하거나, 다른 칸의 값을 버린다 | 보내기, 저장, 게시, 커밋, 필터 적용, 검색, 기존 작업 열기 | 실행하지 않는다. 버튼이 "준비됨"이 된다. 답은 `awaiting_user` |

"준비됨"의 규칙:

- 버튼을 강조하고 "AI 가 준비함"과 AI 가 채운 칸의 수를 보인다. 사용자가 누르면 보통의 누름과 같이 실행된다.
- 준비된 surface 의 칸을 모델은 채우지 못한다 (`armed`). 그래서 사용자가 읽은 값과 보내는 값이 같다.
- 준비된 surface 의 칸이 바뀌면 준비가 풀린다.
- 모델이 직접 실행해야 하는 일은 기존 문으로 한다: kernel 명령 (`caller` 기록), 확장 operation (plan 34 의 actor 와
  정책).

### 5.6 사건과 기다리기

- 종류: `field_changed`, `focus`, `selection`, `action_invoked`, `panel`. 사건은 `actor` (`user` 또는 `agent`) 를
  가진다. 사용자의 답은 사건이 아니다 (§5.7).
- 사건은 잃어도 되는 정보이다. 그 스레드의 턴이 도는 동안만 모으고, 턴이 끝나면 버린다. 모으는 동안 창에 "AI 가
  이 창을 보는 중"을 보인다.
- `field_changed` 는 300ms 로 묶는다. 창마다 256개까지 둔다. 넘치면 `resync: true` 이고 모델은 snapshot 을 다시
  읽는다.
- `ui_wait` 는 한 번에 10초까지, 한 턴에 합쳐 5분까지 기다린다. 넘으면 `budget_exhausted` 이다. main 이 센다.

### 5.7 묻기와 보이기

- `ui_ask` 와 `ui_present` 는 바로 답한다. 도구 호출이 사용자를 기다리지 않는다.
- **답은 사용자 메시지이다.** 사용자가 폼을 내거나 view 의 버튼을 누르면, Desktop 이 정해진 모양의 사용자 메시지를
  그 대화에 보낸다. 메시지는 `ask_id` 또는 `view_id` 와 값을 가진다. 턴이 도는 중이면 입력창의 지금 규칙(추가 지시
  또는 다음 턴 예약)을 따른다.
- **답한 상태는 기록에서 읽는다.** 뒤에 그 id 를 가진 사용자 메시지가 있으면 답한 것이다. 그래서 재시작과 다시 열기
  뒤에도 같은 답을 두 번 내지 못한다.
- 묻기의 카드는 승인 카드와 다른 컴포넌트이다. `ApprovalPrompt` 안에 그리지 않는다. 스키마를 칸으로 바꾸는 코드만
  함께 쓴다 (`shared/elicitation.ts`, AU8 에서 옮김). 카드는 "에이전트가 물음"과 "답은 대화 기록에 남습니다. 비밀 값을 넣지
  마세요"를 보인다. 비밀 입력 칸은 없다.
- `schema` 는 MCP elicitation 의 폼 스키마와 같은 모양이다 (글, 수, 예/아니오, 하나 고르기, 여럿 고르기).
- view 는 선언형 JSON 이다. 부품: `text` (Markdown), `table`, `list`, `fields`, `actions`. HTML, 스크립트, 원격
  이미지는 없다. 동작은 `reply` (답 메시지)와 `open` (`akra:` 참조) 두 가지이다.
- view 는 대화에서 그 도구 호출 항목(`mcpToolCall` 의 `arguments`)의 자리에 그린다. 스레드를 다시 열면 기록에서 다시
  그린다. 다시 그리는 데에는 MCP 서버가 필요 없다.

### 5.8 참조 (`akra:` 링크)

- 모양: `akra:panel/<id>`, `akra:review?path=…&line=…`, `akra:commit/<sha>`, `akra:task/<id>`, `akra:thread/<id>`.
  확장의 항목은 plan 34 §7 의 `akra-ext:` 를 쓴다.
- 답변의 Markdown 링크가 이 모양이면 버튼이 된다 (`akra-storage:` 의 일반화). 사용자가 누르면 그 위치를 연다.
- `ui_open` 은 옆 패널과 패널 안의 위치만 연다. 스레드와 본문 보기의 참조는 `needs_user` 로 답하고, 창에
  "AI 가 가리킴 · 열기" 칩을 보인다.

### 5.9 켜기와 표시

- 설정 "AI 화면 조작"이 켜져 있으면 Desktop 이 대화에 UI 도구 묶음을 등록한다. 대화마다 끌 수 있다.
  main 은 이미 등록한 대화에도 현재 전역 설정과 대화별 설정을 모두 적용한다. 전역 설정을 끄면 창 유무와
  무관하게 모든 새 `ui_*` 요청을 거절하며, 질문·뷰의 id 나 사이드바 질문 알림을 만들지 않는다.
  이미 기록된 카드와 대화별 설정은 유지한다. renderer 응답을 기다리는 모든 UI 요청은 처리 중 전역 설정·대화별
  설정·등록·표시 대화가 바뀌면 늦은 결과를 대화에 전달하지 않는다. 다시 켜거나 다른 대화를 거쳐 원래 대화로
  돌아와도 이전 결과는 보내지 않는다. `ui_wait` 는 기다리던 턴이 바뀐 결과도 보내지 않는다.
  이 검사는 renderer 가 이미 수행한 동작을 취소하거나 되돌리지 않으며, 요청을 재실행하지 않는다.
- 켜는 화면은 "모델이 허용한 칸의 값을 읽고, 그 값은 대화 기록에 남는다"를 말한다.
- 모델이 연 패널에는 "AI 가 열었음"을 보인다.

### 5.10 위협과 대응

| 위협 | 대응 |
| --- | --- |
| 모델이 승인이나 정책을 다룬다 | 허용 목록 시험과 `data-agent-deny`. 승인과 정책 화면은 목록에 넣지 못한다 |
| 주입된 글이 위험한 폼을 채우고 사용자를 속인다 | `commit` 은 사람이 누른다. 준비 뒤에는 모델이 칸을 못 바꾼다. AI 가 채운 칸을 표시한다 |
| 채우기만으로 요청이 나간다 | 그런 칸은 표시할 수 없다 (§5.3 의 조건 1 – 3) |
| 모델이 다른 대화나 민감한 값을 읽는다 | 그 스레드를 보이는 창의 허용한 요소만 읽는다. 민감 입력 경로는 표시할 수 없다 |
| 모델이 폼으로 비밀을 묻는다 | 다른 모양의 카드, "에이전트가 물음", 기록에 남는다는 경고 |
| 입력 충돌과 포커스 뺏기 | `expected`, `user_editing`, 옆 패널만 |
| 모델 사용량이 늘어난다 | 사건은 턴을 시작하지 않는다. `ui_wait` 예산 |
| 다른 프로세스가 broker 를 부른다 | 지금의 토큰과 비공개 IPC 를 쓴다 |

## 6. 조각과 합격 기준

모든 기준은 모델 턴 없이 확인한다. "요청이 없다"는 가짜 Gateway 가 받은 JSON-RPC 요청과 main 의 IPC 쓰기를 센다.

| 조각 | 사용자가 얻는 것 | 합격 기준 | 선행 |
| --- | --- | --- | --- |
| AU1 가리키기 | 답변의 `akra:` 링크가 버튼이 된다 | 버튼이 패널, 검토 위치, 커밋, 스레드를 연다. 모르는 참조는 보통 글이다 | 없음 |
| AU2 보는 것 넘기기 | 입력창의 "보는 중" 칩 | 칩이 선택한 커밋, 브라우저 주소, 업무 항목을 #2826 의 첨부로 담는다. diff 줄은 #2827 이 한다 | 없음 |
| AU3 통로 | 모델이 패널을 열고 창 상태를 읽는다 | 등록 하나가 두 도구 묶음을 가진다. `ui_open` 과 창 한 줄의 `ui_snapshot` 이 MCP frame 으로 통과한다. 다른 스레드를 보이는 창은 `not_visible` 이다. 스레드 참조는 `needs_user` 이다 | 없음 |
| AU4 요소 규약 | 모델이 칸과 버튼을 본다 | 허용 목록 시험이 목록 밖의 `data-agent-` 를 막는다. `data-agent-deny` 아래는 snapshot 에 없다. 작업 편집기의 제목과 설명이 snapshot 에 나온다. "기존 작업 열기"와 저장은 `commit` 으로 나온다 | AU3 |
| AU5 채우기 | 모델이 입력 칸을 채운다 | 글, `select`, checkbox 가 채워지고 React 상태가 바뀐다. 채우는 동안 요청이 없다. `stale`, `user_editing`, 비밀 칸 거절, 되돌리기가 통과한다 | AU4 |
| AU6 누르기 | 모델이 버튼을 준비하고 사용자가 누른다 | `local` 은 요청 없이 실행된다. `commit` 은 사용자가 누르기 전에 요청이 없다. 준비 뒤의 `ui_fill` 은 `armed` 이다. 칸이 바뀌면 준비가 풀린다 | AU5 |
| AU7 듣기 | 모델이 사용자의 동작에 반응한다 | 사용자의 값 변경이 1초 안에 `ui_wait` 로 온다. 턴 밖에서는 사건을 모으지 않는다. 예산을 넘으면 `budget_exhausted` 이다 | AU4 |
| AU8 묻기 | 모델이 폼으로 묻는다 | 카드가 승인 카드와 다른 컴포넌트이다. 답이 `ask_id` 를 가진 `turn/start` 하나로 나간다. 다시 연 뒤에는 답한 카드가 닫혀 있다 | AU3 |
| AU9 보이기 | 모델이 카드, 표, 버튼을 그린다 | view 가 도구 호출 항목의 자리에 보이고 다시 열어도 보인다. HTML 과 원격 이미지는 그려지지 않는다. 버튼의 답은 AU8 과 같다 | AU8 |
| AU10 표면 넓히기 | 나머지 화면의 칸과 버튼 | 화면마다 하위 항목 하나: 조건(§5.3) 확인 기록, snapshot 에 나옴, 채우는 동안 요청 없음. 후보: 입력창 (채우기가 `@` 언급 검색을 일으키지 않는 길이 먼저이다. 다음 턴 설정은 `data-agent-deny` 이다), 브라우저 주소 칸, 그래프 필터, 검토의 메모 칸, 커밋 메시지 | AU6 |
| AU11 만들기 | 사람이 view 카드의 "패널에 저장"을 눌러 view 를 "보기" 패널에 남긴다 | 저장한 view 가 같은 부품과 검사로 패널에 보이고 지울 수 있다. 답 버튼은 꺼져 있고, 열기 버튼은 view 를 그린 스레드를 열었을 때만 동작한다. 저장은 이 컴퓨터의 localStorage 에만 한다. 모델은 저장하지 못한다 | AU9 |

## 7. 검증

- 수집기, 채우기, 허용 목록 시험은 vitest 로 한다.
- MCP 서버와 broker 는 `desktop/test/browserMcp.test.ts`, `browserMcpBroker.test.ts` 의 방법을 쓴다. broker 의
  실제 실행 파일은 `desktop/test/e2e/browserBridge.mjs` 처럼 `AKRA_GATEWAY_BIN` 으로 확인한다.
- 화면은 가짜 Gateway 와 숨긴 창의 e2e 로 한다. 시험이 MCP frame 을 직접 보낸다.
- 모델이 도구를 실제로 고르는지는 모델 턴이 필요하다. 사용자가 허락한 뒤에 한 번 확인한다 (plan 17 D-13).

## 8. 다른 결정과의 관계

- **R9 의 "앱 화면은 조작하지 않는다"를 바꾼다.** R9 는 에이전트의 조작 대상을 브라우저 보기로 한정한다. §1 의 요청이
  이 줄을 넓힌다. 이 문서가 승인되면 R9 의 그 줄을 고친다. 다른 창과 OS 는 지금처럼 조작하지 않는다.
- **KP-05 를 넓힌다.** KP-05 는 "MCP 는 핵심·위험 조작만"이다. 화면 조작은 그 범위에 없었다. 이 문서는 "스레드에
  묶인 신원과 대화 안의 view 가 필요한 조작"을 MCP 의 범위에 더한다. CLI 와 skill 은 기본 입구로 남는다.
- **plan 34 는 그대로이다.** 확장 operation 의 호출, actor, 정책, 넘김은 plan 34 가 한다. 확장 패널은 이 계획의
  허용 목록에 넣지 못한다.
- **plan 26 §4 의 mod 거절**은 AU11 에서 다시 본다. 선언형 view 는 코드를 실행하지 않으므로 격리 경계가 작다.
- **plan 20 의 "알아채고 제안"**은 kernel 이 주체이다 (#2819). 이 계획은 대화 안의 모델이 주체이다.
- **화면 증거 계획** (열린 PR #3161) 은 캡처를 쓴다. 이 계획은 글 snapshot 만 쓴다.

### 8.1 "client 는 얇게"와의 차이

수집기, 사건 버퍼, 예산은 Desktop 에 있다. kernel 에 두지 않는 이유는 세 가지이다.

- 다루는 상태가 창의 것이다: 열린 패널, 칸의 값, 포커스. kernel 은 이 상태를 가지지 않는다.
- 대화와 저장소를 바꾸는 결정은 Desktop 에 생기지 않는다. 사용자의 답은 보통의 사용자 메시지이고, 실행은 사용자의
  누름이며, 모델의 직접 실행은 기존의 kernel 과 확장의 문으로 간다.
- 브라우저 에이전트가 같은 자리에 있다 (R9: "판단과 상태는 main 에 둔다").

Desktop 에 두는 판단은 허용 여부(§5.3)와 예산(§5.6)뿐이다. 이것이 늘어나면 kernel 로 옮길지 다시 본다.

## 9. 하지 않는 것

- 좌표 클릭, 키 입력 합성, OS 수준 조작.
- 터미널에 글자 넣기. 한 글자가 명령이 되는 프로그램이 있다.
- 위임 ChatGPT 창과 원격 호스트 창의 조작.
- kernel 이 낸 대화와 무인 worker 의 화면 조작. kernel 대화의 폼 거절은 plan 20 의 주의 채널에서 다룬다.
- Akra 밖 에이전트의 CLI 입구. 필요가 생기면 broker 에 CLI 클라이언트를 더한다.
- MCP Apps 의 HTML iframe. 프로토콜에 `mcpAppUi` 는 있으나 격리 설계가 크다.
- 이슈 초안, 이슈 만들기, vault, 자격 증명 화면의 표시.

## 10. 사용자가 정할 것

- Q1. "AI 화면 조작"의 기본값. 기본값: 꺼짐. 설정에서 켠다.
- Q2. `commit` 에 "이 대화에서 계속 허용"을 둘지. 기본값: 두지 않는다. 모델이 눌러도 Gateway 의 기록에는 사용자의
  요청으로 남기 때문이다.
- Q3. 폼과 view 의 버튼을 누르면 바로 메시지를 보낼지. 기본값: 보낸다. 사용자의 누름이 전송이다.
- Q4. AU11 을 할지. 결정 (2026-12-10): 한다. 저장은 사람의 누름으로만 하고, 코드를 실행하지 않는 선언형 view 만 저장한다 (#3174).
- Q5. 터미널 입력을 넣을지. 기본값: 넣지 않는다.
- Q6. R9 의 조작 대상과 KP-05 의 범위를 §8 처럼 넓히는 것. 기본값: 넓힌다 (§1 의 요청).

## 11. 확인하지 않은 것

- `thread/resume.config`는 codex 0.171.0에서 모델 턴 없이 MCP 연결을 확인했다 ([#3179](https://github.com/RefinedStone/akra-desktop/pull/3179)).
  #3166 후속은 기존 대화·창별 등록 수명을 이 경로에 연결한다.
- 확인함 (2026-12-08, codex 0.172.0, 실제 모델 턴): stdio MCP 도구 호출은 `tool_timeout_sec` 이 없으면 75초에도
  끊기지 않았고, 설정한 값은 지켰다. `ui_wait` 의 10초는 그 안에 든다. `approval_policy = "never"` 에서 annotation 이
  없는 도구의 직접 호출은 거절되지만, Akra 의 대화에서 `akra_desktop` 도구는 `exec` 로만 노출되어 거절이 없었다.
  기록: [plan 36 실제 모델 턴](../validation/plan36-real-turns.md).
- 스레드마다 MCP 프로세스 1개의 메모리는 #3179 의 Windows 측정값 (helper 37.4 MB) 이다. broker 의 등록 한도 32 의
  동시 부하는 재지 않았다.
- Desktop 대화에 Akra 의 skill 이 보이는지. AU1 의 참조 규약을 모델에 알리는 길이 이것에 달린다.
- 두 창이 같은 view 의 버튼을 같은 때에 누르면 답이 둘 나갈 수 있다. 막는 방법은 정하지 않았다.
- `select` 와 checkbox 의 사건 종류는 React 의 알려진 동작에서 읽었다. 이 renderer 에서 실행해 보지 않았다.
- Herdr 의 값은 공식 문서 0.9.5 에서 읽었다 (<https://herdr.dev/docs/socket-api/>). 저장소의 조사는 설치 앱 0.1.16 이다.
  두 제품의 차이는 확인하지 않았다.
