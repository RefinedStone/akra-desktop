# 42-S3. 나머지 동작과 딸린 창

상태: **Proposed** · 상위: [plan 42](42-akra-computer-use.md) · 선행: S2 · 후속: S4 · 참고: [42-ref](42-ref-official-engine.md) §2.1, §4, §5

## 목표

엔진이 나머지 다섯 동작을 실행한다: `set_value`, `drag`, `paste`, `select_text`, `secondary_action`. 열린 메뉴와 팝오버를
`app_state` 에 같이 보인다.

## 바뀌는 곳

| 위치 | 내용 |
| --- | --- |
| `crates/computer-use/src/domain/action.rs` | 다섯 동작 추가 |
| `crates/computer-use/src/domain/render.rs` | 서식 글 → Markdown, Markdown 위치 → 원본 위치 표 |
| `crates/computer-use/src/platform/macos/pasteboard.rs` (새) | 클립보드 저장·쓰기·복원 |
| `crates/computer-use/src/platform/macos/capture.rs` | 딸린 창(메뉴, 팝오버, 시트) 캡처 |

## 동작 규칙

공통 순서는 S2 와 같다.

### set_value

- 입력: `app`, `element`, `value`(최대 20,000 글자).
- `AXUIElementIsAttributeSettable(kAXValueAttribute)` 이 거짓이면 `action_failed{reason:"not_settable"}`.
- 역할이 `AXSecureTextField` 이면 `not_allowed`.
- 필요하면 `kAXFocusedAttribute = true` → `AXUIElementSetAttributeValue(kAXValueAttribute, 문자열)` → 다시 읽어 같은지 확인.
  다르면 `action_failed{reason:"value_not_applied"}`.
- 대상을 앞으로 가져오지 않는다.

### drag

- 입력: `app`, `from{x,y}`, `to{x,y}`, `steps?`(기본 15).
- 앞 창 정책(S2) → mouseDown(from) → mouseDragged 를 `steps` 번(사이 8 ms) → mouseUp(to). 모두 같은 pid.
- from 과 to 는 모두 창 안이어야 한다. 밖이면 `invalid_argument`.

### paste

- 입력: `app`, `text`(최대 200,000 글자), `format`(`text|markdown|html`, 기본 text).
- 순서:
  1. 지금 클립보드의 모든 항목과 모든 타입 데이터를 저장하고 `changeCount` 를 적는다.
  2. 클립보드를 비우고 쓴다. text → `public.utf8-plain-text`. markdown → HTML 로 바꿔 `public.html` + 원문 plain text.
     html → `public.html` + 태그를 뺀 plain text.
  3. 앞 창 정책 → `cmd+v`.
  4. 앱이 읽을 시간을 기다린다. v1 은 지연 제공(`NSPasteboardItemDataProvider`)으로 "읽음" 을 알고, 최대 2 초 기다린다.
     지연 제공이 어려우면 고정 500 ms 로 시작하고 이 문서에 그 사실을 적는다.
  5. 복원 전 `changeCount` 가 우리가 쓴 값과 다르면(그 사이 사용자가 복사함) 복원하지 않고 결과에 `clipboard_changed: true` 를 넣는다.
  6. 저장한 내용을 되돌린다.
- Markdown → HTML 변환 crate 를 하나 고른다(예: `pulldown-cmark`). 고지를 갱신한다.

### select_text

- 입력: `app`, `element`, `text`, `prefix?`, `suffix?`, `mode`(`select|cursor_before|cursor_after`, 기본 select).
- S1 의 글 만들기에서 서식 글을 Markdown 으로 바꿀 때 Markdown 위치 → 원본 글자 범위 표를 revision 에 저장한다.
- `text` 를 Markdown 글에서 찾는다. 여러 개면 `prefix`/`suffix` 로 좁힌다. 그래도 여러 개면 `action_failed{reason:"ambiguous_text"}`,
  없으면 `action_failed{reason:"text_not_found"}`.
- 원본 범위로 `kAXSelectedTextRangeAttribute` 를 쓴다(cursor 모드는 길이 0).

### secondary_action

- 입력: `app`, `element`, `action`.
- `AXUIElementCopyActionNames` 에 있는 이름만 받는다. 글에 보인 짧은 이름(`Show Menu`)과 AX 이름(`AXShowMenu`) 둘 다 받는다.
- 없는 이름이면 `invalid_argument` 와 가능한 이름 목록.

### 딸린 창

- `app_state` 때 대상 앱의 창 목록(`CGWindowListCopyWindowInfo`, 같은 pid, layer 가 메뉴·팝업)을 본다.
- 열린 메뉴, 팝오버, 시트가 있으면 `SCContentFilter(display:including:[주 창, 딸린 창들])` + `sourceRect`(합친 사각형)로 한 장에 찍는다.
- 접근성 글에도 열린 메뉴(`AXMenu`)를 앞에 보인다.

## 작업 순서

1. Markdown 위치 표를 S1 글 만들기에 넣고 단위 시험한다.
2. `set_value`, `secondary_action`(AX 만 쓰는 것)부터 만든다.
3. `drag`.
4. `paste`: 저장·복원 단위 시험(가짜 클립보드) → macOS adapter → 지연 제공.
5. `select_text`.
6. 딸린 창 캡처.
7. 수동 검증표.

## 시험

| 종류 | 내용 |
| --- | --- |
| 단위 | Markdown 위치 표: 굵게, 링크, 목록, 코드 안의 글을 찾아 원본 범위가 맞음 |
| 단위 | select_text: 여러 후보 + prefix 로 하나, 그래도 여럿 → 오류, 없음 → 오류, cursor 모드 길이 0 |
| 단위 | paste: 저장 → 쓰기 → 복원 순서, 사용자 복사 시 복원하지 않음, 빈 클립보드도 복원 |
| 단위 | set_value: 설정 불가 → 오류, 비밀번호 칸 → `not_allowed`, 다시 읽은 값이 다르면 오류 |
| macOS 수동 | TextEdit 서식 붙이기(html, markdown), 메모 앱 markdown, 붙인 뒤 클립보드 원래 값, 붙이는 중 사용자 복사, Finder 파일 끌기, 슬라이더 끌기, 메뉴 연 상태 `app_state` 그림 |

## 함정

- 클립보드에는 파일 URL, 이미지, 앱 전용 타입이 있다. 모든 타입을 바이트로 저장하고 되돌린다. 일부만 되돌리면 사용자 데이터를 잃는다.
- 지연 제공 항목은 우리 프로세스가 살아 있어야 읽힌다. 엔진이 끝나기 전에 복원한다.
- `select_text` 는 Markdown 변환과 같은 코드에서 표를 만든다. 두 번 만들면 어긋난다.

## 완료 기준

- [ ] 다섯 동작의 단위 시험이 macOS 없이 통과한다.
- [ ] paste 뒤 클립보드가 원래 값(모든 타입)으로 돌아온다(수동 검증).
- [ ] 메뉴가 열린 상태의 `app_state` 그림에 메뉴가 보인다.
