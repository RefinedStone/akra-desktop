# 42-S0. 권한 실측 (개발·패키지 실행 비교)

상태: **Proposed** · 상위: [plan 42](42-akra-computer-use.md) · 선행: 없음 · 후속: S1

## 목표

별도 배포 서명을 사용하지 않는(실제 unsigned/ad-hoc 상태는 각각 기록) Rust 바이너리가 Desktop 의 자식으로 돌 때 macOS 권한이 어떻게 붙는지 실측한다. 결과로 plan 42 §3.2 의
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

## 작업 순서

1. 시험 바이너리를 만든다. 위치: `crates/computer-use/examples/permission_probe.rs` (S1 crate 를 먼저 빈 껍데기로 만든다).
   - `AXIsProcessTrustedWithOptions({kAXTrustedCheckOptionPrompt: false})` 결과를 낸다.
   - `CGPreflightScreenCaptureAccess()` 결과를 낸다.
   - `SCShareableContent` 로 창 목록 수를 낸다(성공/오류 이름만).
   - TextEdit 의 AX 앱 요소에서 `AXFocusedWindow` 제목을 읽는다.
   - listen-only `CGEventTap` 을 만들고 성공 여부를 낸다.
   - 결과는 한 줄 JSON 이다. 화면 내용과 글은 출력하지 않는다.
2. Desktop 개발 실행에 임시 실행 경로를 붙인다. 이 변경은 커밋하지 않는다. main 에서 `spawn(probePath)` 하고 stdout 을 로그로 낸다.
3. 격리된 Mac 시험 사용자와 합성 문서에서 P1~P7을 잰다. 사용자가 시험 앱 권한만 시스템 설정에서 직접 주고 뺀다. 기존 설치·권한은 건드리지 않는다.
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

## 판정 규칙

- 형태별로 실제 권한 귀속·재빌드 후 유지·철회 직후 거절 결과를 기록한다. 일부 형태에서 관찰한 동작을 다른 형태의 보장으로 보지 않는다.
- P4에서 권한이 유지되지 않거나 귀속을 확인할 수 없으면 해당 형태는 미지원으로 둔다.
- P6에서 신뢰할 수 있는 사용자 개입 감지가 확인되지 않으면 쓰기는 비활성화한다. 권한 우회 대안은 사용하지 않는다.

## 함정

- 시스템 설정의 권한 목록은 캐시된다. 바꾼 뒤 대상 프로세스를 다시 띄워서 잰다.
- 화면 기록 권한은 준 뒤 앱을 다시 시작해야 반영되는 경우가 있다.
- 개발 Electron 은 번들 ID 가 `com.github.Electron` 이다. 패키지와 결과가 다를 수 있다. 둘 다 잰다.

## 완료 기준

- [ ] P1~P7 결과 표가 채워졌다.
- [ ] plan 42 §3.2, Q-42-1 이 결과에 맞게 고쳐졌다.
- [ ] 시험 바이너리는 화면 내용과 글을 출력하지 않는다.
