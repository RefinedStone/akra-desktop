# 42-S5. Desktop 화면과 문서

상태: **Proposed** · 상위: [plan 42](42-akra-computer-use.md) · 선행: S4 · 후속: S6

## 목표

사용자가 Desktop 에서 Mac 앱 조작을 켜고, 권한을 주고, 승인한 앱을 관리하고, 조작을 멈추고 재개한다. 현재 제품 문서를 갱신한다.

## 바뀌는 곳

| 위치 | 내용 |
| --- | --- |
| `desktop/src/renderer/views/SettingsDialog.tsx` | 설정 "Mac 앱 조작"(기본 꺼짐), 권한 상태, 승인한 앱 목록 |
| `desktop/src/renderer/session/desktopSession.ts` | 설정이 켜져 있으면 등록 묶음에 `computer` 를 더한다(`prepareAgentUi`, `claimUi` 경로와 같게) |
| `desktop/src/renderer/agentUi/` | 조작 중 띠와 멈춤·재개 버튼 |
| `desktop/src/main/computerAgent/permissions.ts` (새) | 권한 확인과 설정 화면 열기 |
| `desktop/src/preload/`, IPC 채널 | 권한 상태, 승인 목록, 멈춤·재개 |
| `docs/reference/current-product.md` | Desktop 절에 Mac 앱 조작 |
| `docs/validation/desktop-manual-os-checklist.md` | 수동 검증 줄 추가 |

## 화면

### 설정

- 대화 절에 "Mac 앱 조작" 체크 칸. 설명: 새로 만들거나 다시 연 이 Mac 의 대화에 앱 조작 도구를 등록한다. 끄면 기존 대화에서도 조작을 거절한다.
- 켤 때 권한을 확인한다. 없는 권한마다 한 줄: "손쉬운 사용 — 없음 [설정 열기]", "화면 기록 — 없음 [설정 열기]".
  - 설정 열기: `x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility`,
    `x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture`.
  - 화면 기록은 준 뒤 다시 시작이 필요할 수 있다. 필요하면 "Akra 다시 시작" 버튼을 보인다.
- 승인한 앱 목록: 앱 이름, 경로, 승인 날짜, [지우기]. "이 대화에서만" 승인은 보이지 않는다.

### 조작 중 띠

- 대화 창 위쪽에 띠: "Mac 앱 조작 중 · <앱 이름> · Esc 로 이 턴 정지 [멈춤]". 엔진이 동작을 실행하는 동안만 보인다.
- `paused` 이면: "사용자 입력으로 멈췄습니다 [재개]". 재개는 사람만 누른다. 모델 도구로 재개할 수 없다.
- `locked` 이면: "화면이 잠겨 멈췄습니다". 풀린 뒤 사용자가 다시 요청한다.

### 승인 질문

- 기존 MCP elicitation 양식을 쓴다. 보이는 것: 앱 이름, 경로, 위험도, 고위험 경고 한 줄, 선택지.

## 작업 순서

1. 권한 확인 IPC(`permissions.ts` → preload → renderer). 엔진의 `permissions` 결과를 쓴다(엔진이 Desktop 의 자식이라 같은 권한이다).
2. 설정 칸과 권한 줄.
3. 등록 묶음에 `computer` 넣기. 끄면 S4 판정 1단계로 거절되는지 확인한다.
4. 조작 중 띠, 멈춤·재개.
5. 승인 목록 보기·지우기.
6. 문서 갱신: `current-product.md`, 수동 검증표, plan 42 상태 줄.
7. `cd desktop && npm run e2e` 로 화면 시험, 실제 창 캡처를 PR 에 붙인다.

## 시험

| 종류 | 내용 |
| --- | --- |
| 단위 | 설정 꺼짐 → 묶음에 `computer` 없음, 켬 → 있음. 원격 대화 → 없음 |
| 단위 | 권한 상태 표시(없음/있음 조합 4개) |
| e2e | 설정 켜기, 권한 줄, 띠 표시(가짜 상태), 재개 버튼, 승인 지우기 |
| 수동 | 실제 권한 주기 흐름, 화면 기록 뒤 다시 시작, 띠와 Esc |

## 완료 기준

- [ ] 설정 기본값이 꺼짐이다.
- [ ] 재개는 사람만 할 수 있다(모델 도구가 없다).
- [ ] `current-product.md` 와 수동 검증표가 갱신되었다.
- [ ] PR 에 실제 화면 캡처가 있다.
