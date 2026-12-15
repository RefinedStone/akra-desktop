# 42-S0. 권한 실측 (서명 없는 자식 프로세스)

상태: **Proposed** · 상위: [plan 42](42-akra-computer-use.md) · 선행: 없음 · 후속: S1

## 목표

서명하지 않은(ad-hoc) Rust 바이너리가 Desktop 의 자식으로 돌 때 macOS 권한이 어떻게 붙는지 실측한다. 결과로 plan 42 §3.2 의
가정을 확정하거나 고친다. 제품 코드는 바꾸지 않는다.

## 확인할 질문

| ID | 질문 | 판정 방법 |
| --- | --- | --- |
| P1 | Desktop(개발 실행 = Electron)이 띄운 자식의 손쉬운 사용 권한은 누구에게 붙나 | 시스템 설정 > 손쉬운 사용 목록에 뜨는 이름, `AXIsProcessTrusted()` 결과 |
| P2 | 패키지된 Akra Desktop 에서는 어떤가 | 같음 |
| P3 | 화면 기록 권한은 누구에게 붙나 | `CGPreflightScreenCaptureAccess()`, `SCShareableContent` 성공 여부 |
| P4 | 자식 바이너리를 다시 빌드(cdhash 바뀜)하면 권한이 유지되나 | 빌드 전후 P1·P3 결과 비교 |
| P5 | Desktop 을 다시 빌드하면 유지되나 | 같음 |
| P6 | listen-only `CGEventTap`(사용자 개입 감지)에 입력 모니터링 권한이 필요한가 | tap 생성 성공 여부, 설정 목록 |
| P7 | 터미널에서 띄운 `akra-gateway desktop-computer-use`(개발 경로)는 어떤가 | 권한이 터미널 앱에 붙는지 |
| P8 | `CGEventPostToPid` 로 보낸 키가 뒤에 있는 TextEdit 에 들어가나 | 결과 표 (S2 의 앞 창 정책 근거) |

## 작업 순서

1. 시험 바이너리를 만든다. 위치: `crates/computer-use/examples/permission_probe.rs` (S1 crate 를 먼저 빈 껍데기로 만든다).
   - `AXIsProcessTrustedWithOptions({kAXTrustedCheckOptionPrompt: false})` 결과를 낸다.
   - `CGPreflightScreenCaptureAccess()` 결과를 낸다.
   - `SCShareableContent` 로 창 목록 수를 낸다(성공/오류 이름만).
   - TextEdit 의 AX 앱 요소에서 `AXFocusedWindow` 제목을 읽는다.
   - listen-only `CGEventTap` 을 만들고 성공 여부를 낸다.
   - 옵션 `--post-key`: TextEdit pid 에 `CGEventPostToPid` 로 `a` 키를 보낸다.
   - 결과는 한 줄 JSON 이다. 화면 내용과 글은 출력하지 않는다.
2. Desktop 개발 실행에 임시 실행 경로를 붙인다. 이 변경은 커밋하지 않는다. main 에서 `spawn(probePath)` 하고 stdout 을 로그로 낸다.
3. P1~P8 을 차례로 잰다. 권한은 시스템 설정에서 직접 주고 뺀다. 매 단계 전에 `tccutil reset Accessibility <bundle id>` 로
   깨끗하게 시작하는 것을 원칙으로 한다(대상 번들만, 전체 reset 금지).
4. 결과 표를 이 문서 "결과" 절에 적는다. 날짜, macOS 버전, Desktop 실행 형태를 같이 적는다.
5. plan 42 §3.2 와 Q-42-1 을 결과에 맞게 고친다.

## 결과 (실측 뒤 채운다)

| ID | 결과 | 비고 |
| --- | --- | --- |
| P1 | | |
| P2 | | |
| P3 | | |
| P4 | | |
| P5 | | |
| P6 | | |
| P7 | | |
| P8 | | |

## 판정 규칙

- P1·P3 이 "Desktop 에 붙음" 이고 P4 가 "유지" 이면 plan 42 §3.2 를 그대로 둔다.
- P4 가 "잃음" 이면 엔진을 Desktop 프로세스의 책임 아래 두는 다른 방법(예: Desktop 번들 안 고정 경로의 helper)을 Q-42-1 에서 고른다.
- P6 이 "입력 모니터링 필요" 이면 S4 의 사용자 개입 감지를 HID 카운터 방식(`CGEventSourceCounterForEventType`)으로 바꾼다.
- P8 이 "안 들어감" 이면 S2 의 합성 입력은 앱을 앞으로 가져온 뒤에만 보낸다.

## 함정

- 시스템 설정의 권한 목록은 캐시된다. 바꾼 뒤 대상 프로세스를 다시 띄워서 잰다.
- 화면 기록 권한은 준 뒤 앱을 다시 시작해야 반영되는 경우가 있다.
- 개발 Electron 은 번들 ID 가 `com.github.Electron` 이다. 패키지와 결과가 다를 수 있다. 둘 다 잰다.
- 이 기기에는 공식 Computer Use 가 설치되어 있다. 그 앱의 권한 항목과 헷갈리지 않게 이름을 확인한다.

## 완료 기준

- [ ] P1~P8 결과 표가 채워졌다.
- [ ] plan 42 §3.2, Q-42-1 이 결과에 맞게 고쳐졌다.
- [ ] 시험 바이너리는 화면 내용과 글을 출력하지 않는다.
