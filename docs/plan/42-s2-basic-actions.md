# 42-S2. 기본 동작: click, type, key, scroll

상태: **Proposed** · 상위: [plan 42](42-akra-computer-use.md) · 선행: S1 · 후속: S3 · 참고: [42-ref](42-ref-official-engine.md) §5, §6

## 목표

엔진이 네 동작을 실행한다: `click`, `type`, `key`, `scroll`. 동작마다 기한, `stale` 판정, 누른 입력 놓기, 안정 대기를 지킨다.
아직 Desktop 에 연결하지 않는다.

## 바뀌는 곳

| 위치 | 내용 |
| --- | --- |
| `crates/computer-use/src/domain/action.rs` (새) | `Action` enum, 위치 지정(`Target::Element(n)` / `Target::Point{x,y}`), 키 조합 파서 |
| `crates/computer-use/src/domain/keys.rs` (새) | 키 이름 표(xdotool keysym + 별칭) → 논리 키 |
| `crates/computer-use/src/input.rs` (새) | 누름 목록(`PressedInputs`)과 역순 해제 |
| `crates/computer-use/src/port.rs` | 동작 메서드 추가 |
| `crates/computer-use/src/platform/macos/input.rs` (새) | CGEvent 만들기와 보내기, 자판 배열 역표 |
| `crates/computer-use/src/service.rs` | 동작 처리, revision 확인, 안정 대기 |

## 동작 규칙

### 공통 순서 (동작 하나)

1. 기한이 지났으면 `timeout`.
2. 잠김·다른 사용자 세션이면 `locked`.
3. 같은 앱의 revision 이 없으면 `stale`("상태를 먼저 읽어라"). revision 은 그 턴 안의 것만 인정한다.
4. 요소 번호면 표에서 찾는다. 요소가 무효이면 같은 경로·역할·제목으로 다시 찾는다. 0개나 2개 이상이면 `stale`.
5. 좌표면 창 frame 을 다시 읽는다. revision 때와 다르면 `stale`.
   화면 좌표 = 창 원점(pt) + (x, y) × `scale_factor`.
6. 앞 창 정책(아래)을 적용한다.
7. 실행한다. 누른 키와 버튼은 `PressedInputs` 에 기록한다.
8. 성공·오류·기한·취소 모든 경로에서 `PressedInputs` 를 역순으로 놓는다(Rust `Drop`).
9. 안정 대기: AX 알림이 100 ms 동안 없을 때까지, 최대 1.5 초.
10. 결과 `{ done: true }`. 그림이나 글은 주지 않는다. 모델이 `app_state` 를 다시 부른다.

### 앞 창 정책 (공개 API 만)

- AX 동작(`AXPress`, `AXValue` 쓰기)은 대상을 앞으로 가져오지 않고 실행한다.
- 합성 키·마우스 이벤트가 필요하면 대상 앱을 앞으로 가져온 뒤(`NSRunningApplication.activate`) `CGEventPostToPid` 로 보낸다.
  S0 의 P8 결과가 "뒤 창에도 들어감" 이면 앞으로 가져오지 않는 길을 앱별로 연다.
- 실제 마우스 커서를 옮기지 않는다(`CGWarpMouseCursorPosition` 금지). 마우스 이벤트에 위치만 넣는다.
- 공식 엔진의 비공개 포커스 조작은 따라 하지 않는다.

### click

- 입력: `app`, `element` 또는 `x,y`, `count`(1–3, 기본 1), `button`(`left|right|middle`, 기본 left), `modifiers?`(키 조합), `hold_ms?`(0–30,000).
- 요소이고 count 1, left, 수정자 없음, 요소에 `AXPress` 가 있으면 `AXUIElementPerformAction(kAXPressAction)`.
- 그 밖은 요소 중심(또는 좌표)에 합성 클릭: 수정자 누름 → mouseDown → `hold_ms`(기본 50) → mouseUp → 수정자 뗌.
  더블·트리플 클릭은 `kCGMouseEventClickState` 를 1, 2, 3 으로 올린다.
- 오른쪽 클릭은 컨텍스트 메뉴가 뜬다. 메뉴는 S3 에서 딸린 창 캡처로 보인다.

### type

- 입력: `app`, `text`(1–4,000 글자). 빈 글은 오류.
- 글자마다 현재 자판 배열(`TISCopyCurrentKeyboardLayoutInputSource` + `UCKeyTranslate` 역표)에서 (keyCode, 수정자)를 찾는다.
  keyDown/keyUp 에 `CGEventKeyboardSetUnicodeString` 으로 그 글자를 붙인다. 역표에 없는 글자(한글, 이모지)는 keyCode 0 + 유니코드만 보낸다.
- 이벤트 사이 2 ms. `\n` 은 Return, `\t` 는 Tab.
- 한글 IME 가 켜져 있으면 조합 상태가 남을 수 있다. S2 수동 시험으로 확인하고, 문제가 있으면 모델 설명에 "긴 글과 한글은 paste" 를 적는다.

### key

- 입력: `app`, `chord`(예 `cmd+s`, `ctrl+shift+Tab`, `Return`, `KP_0`), `hold_ms?`.
- 파서: `+` 로 나누고 앞뒤 공백을 지운다. 마지막이 키, 나머지가 수정자. 대소문자는 표에서 찾을 때만 무시한다.
- 수정자 별칭: `cmd|command|super|Super_L|Super_R|meta|Meta_L|Meta_R` → Command, `alt|option|Alt_L|Alt_R` → Option,
  `ctrl|control|Control_L|Control_R` → Control, `shift|Shift_L|Shift_R` → Shift, `fn` → Function. `Hyper_*` 는 받지 않는다(오류).
- 키 표: 글자·숫자, `Return`, `Tab`, `space`, `BackSpace`, `Delete`, `Escape`, `Home`, `End`, `Page_Up|Prior`, `Page_Down|Next`,
  화살표 `Up|Down|Left|Right`, `F1`–`F20`, `KP_0`–`KP_9`, `KP_Enter`, 기호 이름(`plus`, `minus`, `comma`, `period`, `slash`, …).
  글자 키는 자판 배열 역표로 keyCode 를 찾는다. 기능 키는 고정 keyCode 표를 쓴다.
- 이벤트: flagsChanged(수정자 켬) → keyDown → keyUp → flagsChanged(시작 때 읽은 수정자 상태로 되돌림).

### scroll

- 입력: `app`, `element` 또는 `x,y`, `direction`(`up|down|left|right`), `pages`(0 초과 10 이하, 기본 1).
- 양 = round(pages × max(대상 높이 또는 너비 pt, 100)). 픽셀 단위 휠 이벤트(`kCGScrollEventUnitPixel`)로 5개로 나눠 보낸다.
- 부호: up 은 내용 위쪽을 보이게 한다 = deltaY 양수. left 는 deltaX 양수.
- 요소가 `AXScrollArea` 이고 방향에 맞는 `AXScroll*ByPage` 동작이 있으면 그것을 먼저 쓴다.

## 계약 추가

| `request.type` | 필드 |
| --- | --- |
| `click` | `app`, `element?`, `x?`, `y?`, `count?`, `button?`, `modifiers?`, `hold_ms?` |
| `type` | `app`, `text` |
| `key` | `app`, `chord`, `hold_ms?` |
| `scroll` | `app`, `element?`, `x?`, `y?`, `direction`, `pages?` |

- `element` 와 `x,y` 는 하나만 준다. 둘 다 주거나 둘 다 없으면 `invalid_argument`.
- 새 오류: `invalid_argument`, `stale`, `element_not_found`, `action_failed{reason}`.

## 작업 순서

1. 키 표와 파서를 순수 코드로 만들고 시험한다.
2. `PressedInputs` 와 역순 해제를 만들고, 가짜 port 의 이벤트 기록으로 시험한다(오류·기한·panic 경로 포함).
3. 공통 순서 1–5, 9–10 을 service 에 만든다. 가짜 port 로 `stale` 경로를 시험한다.
4. macOS adapter: 마우스 이벤트, 키 이벤트, 자판 배열 역표, 스크롤.
5. 앞 창 정책을 넣는다. S0 P8 결과를 따른다.
6. 수동 검증표를 돌리고 결과를 이 문서에 적는다.

## 시험

| 종류 | 내용 |
| --- | --- |
| 단위 | 키 파서: `"ctrl + a"`, `Return`/`return`, `KP_0`, `F13`, `super+shift+4`, 알 수 없는 이름 → 오류, `Hyper_L` → 오류 |
| 단위 | 키 이벤트 순서(flagsChanged, down, up, flagsChanged 복원), 클릭 수 2/3 의 clickState |
| 단위 | 역순 해제: 동작 중 오류, 기한 초과, panic 뒤에도 놓기 이벤트가 기록됨 |
| 단위 | `stale`: revision 없음, 다른 턴의 revision, 창 이동, 요소 재검색 0개/2개 |
| 단위 | 스크롤 양과 부호, pages 0 → 오류, 10.5 → 오류 |
| macOS 수동 | TextEdit: 버튼 클릭, 글 입력(ASCII, 대문자, 기호, 한글, 이모지), `cmd+a`, 스크롤. Finder 더블 클릭. 비 US 자판 1개에서 같은 결과 |

## 함정

- 합성 이벤트는 앱을 앞으로 가져온 직후 바로 보내면 사라질 수 있다. 활성화 뒤 대상 앱이 실제로 앞에 왔는지(`frontmostApplication`) 기한 안에서 확인하고 보낸다.
- `kCGEventSourceUserData` 에 Akra 표식을 넣는다. S4 의 사용자 개입 감지가 이 표식으로 합성 입력을 거른다.
- 수정자 복원을 빼먹으면 사용자의 키보드가 Command 가 눌린 상태로 남는다. 시험으로 막는다.

## 완료 기준

- [ ] 단위 시험이 macOS 없이 통과한다.
- [ ] 수동 검증표의 모든 줄에 결과가 있다.
- [ ] 어떤 경로로 끝나도 누른 키와 버튼이 남지 않는다(시험).
