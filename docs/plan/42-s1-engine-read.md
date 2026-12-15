# 42-S1. 엔진 crate 와 읽기 도구

상태: **Proposed** · 상위: [plan 42](42-akra-computer-use.md) · 선행: S0 · 후속: S2 · 참고: [42-ref](42-ref-official-engine.md) §2–§4

## 목표

`crates/computer-use` 를 만들고, stdio 서버 `akra-gateway desktop-computer-use` 로 읽기 요청 두 개를 처리한다:
`list_apps`, `app_state`. 아직 Desktop 에 연결하지 않는다. 화면은 바꾸지 않는다.

## 바뀌는 곳

| 위치 | 내용 |
| --- | --- |
| `crates/computer-use/` (새, 패키지 이름 `akra-computer-use`) | 도메인 타입, 접근성 글 만들기, 플랫폼 port, macOS adapter, 가짜 adapter |
| `Cargo.toml` (workspace) | `crates/*` 로 이미 들어간다. 루트 패키지의 의존성에 새 crate 를 더한다 |
| `src/adapter/inbound/desktop_computer_use/` (새) | stdio 프레임 서버. 요청을 crate 의 서비스로 넘긴다 |
| `src/adapter/inbound/mod.rs`, `src/adapter/inbound/gateway/mod.rs` | `GatewayCommand::DesktopComputerUse`, `parse_args` 에 `desktop-computer-use` |
| `tests/architecture_boundaries.rs` | 새 crate 의 방향 규칙(아래)을 더한다 |

## crate 구조

```text
crates/computer-use/src/
  lib.rs                 // 공개: ComputerUseService, 요청·응답 타입
  domain/
    app.rs               // AppId, AppInfo, AppTarget(경로로 고정)
    tree.rs              // UiNode, UiTree (플랫폼과 무관한 값)
    render.rs            // 가지치기 + 글 만들기 + 번호 표
    revision.rs          // StateRevision { id, app, element_table, window_frame, scale_factor }
    error.rs             // ComputerUseError (§계약)
  port.rs                // PlatformPort trait
  service.rs             // ComputerUseService: 세션, revision 보관, 요청 처리
  platform/
    macos/{mod,ax,apps,capture}.rs   // #[cfg(target_os = "macos")]
    fake.rs              // 시험용. 고정 트리와 고정 그림
```

- 방향: `service → port ← platform`. `domain` 은 `objc2` 를 import 하지 않는다. 구조 시험으로 막는다.
- 이름 규칙: 저장소 규칙대로 `Service`, `Port`, `Request`, `Response`.

### PlatformPort (S1 범위)

```rust
pub trait PlatformPort {
    fn permissions(&self) -> PermissionState;                 // accessibility, screen_recording
    fn list_apps(&self) -> Result<Vec<AppInfo>, ComputerUseError>;
    fn resolve_app(&self, spec: &str) -> Result<AppTarget, ComputerUseError>;
    fn read_tree(&self, app: &AppTarget, limits: &TreeLimits) -> Result<UiTree, ComputerUseError>;
    fn capture_window(&self, app: &AppTarget, max_long_edge: u32) -> Result<Capture, ComputerUseError>;
    fn session_state(&self) -> SessionState;                  // locked, on_console
}
```

- `UiTree` 의 각 노드는 플랫폼 핸들(`NodeHandle`, macOS 에서는 `AXUIElementRef` 보관)을 불투명 값으로 든다.
- 동작 메서드는 S2 에서 더한다.

## 작업 순서

1. **의존성 정하기.** macOS 바인딩 후보: `objc2`, `objc2-foundation`, `objc2-app-kit`(NSWorkspace, NSRunningApplication, NSScreen),
   `objc2-application-services`(AXUIElement), `objc2-core-foundation`, `objc2-core-graphics`, `objc2-screen-capture-kit`,
   이미지 인코딩. 각 crate 에 필요한 API 가 실제로 있는지 먼저 확인한다. 없는 것은 작은 `extern "C"` 선언으로 부른다.
   모두 `[target.'cfg(target_os = "macos")'.dependencies]` 에 둔다. `THIRD_PARTY_NOTICES/` 를 갱신한다.
2. **도메인과 가짜 adapter.** `UiTree`, 가지치기, 글 만들기, 번호 표를 순수 함수로 만들고 가짜 트리로 시험한다(아래 시험 표).
3. **앱 목록.** `NSWorkspace.runningApplications`(activationPolicy regular) + Spotlight 최근 14일 질의(`MDQueryCreate`, 기한 2초).
   Spotlight 가 실패하면 실행 중 앱만 낸다. 결과: `{ id(번들 ID), name, path, running, frontmost, last_used?, use_count? }`.
4. **앱 풀기.** 순서: 절대 경로 → 번들 ID(실행 중 우선. 경로가 여럿이면 `ambiguous_app` + 후보) → 표시 이름(대소문자 무시) → `app_not_found`.
   결과 `AppTarget` 은 번들 경로와 pid 를 고정한다. 꺼진 앱은 `NSWorkspace.openApplication(at:configuration:)` 에
   `activates = false` 로 띄우고 창이 생길 때까지 기다린다(기한 안).
5. **트리 읽기.** `AXUIElementCreateApplication(pid)` → `AXFocusedWindow` → 없으면 `AXMainWindow` → `AXWindows[0]`.
   노드마다 `AXUIElementCopyMultipleAttributeValues` 로 속성 묶음을 한 번에 읽는다(묶음은 42-ref §2.1).
   - 한도(`TreeLimits` 기본): 깊이 40, 노드 2,000, 값 글자 2,000. `AXVisibleRows`/`AXVisibleChildren` 이 있으면 그것만 내려간다.
   - Electron 판정(번들 안 `Electron Framework.framework`)이면 앱 요소에 `AXManualAccessibility = true` 를 쓰고, 세션 끝에 되돌린다.
   - `AXSecureTextField` 의 값은 읽지 않는다. 노드는 남기고 값 자리에 `secure` 표시만 둔다.
   - 요청 하나의 AX 호출은 `AXUIElementSetMessagingTimeout`(1초)으로 묶는다. 응답 없는 앱이 엔진을 멈추지 않게 한다.
6. **가지치기와 글.** 42-ref §2.2 의 9단계를 우리 구현으로 만든다. 글 모양은 아래 "글 형식". 들여쓰기는 공백 2칸.
7. **스크린샷.** `SCShareableContent` → 대상 창 → `SCContentFilter(desktopIndependentWindow:)` → `SCStreamConfiguration`
   (`showsCursor=false`, `ignoreShadowsSingleWindow=true`, `shouldBeOpaque=true`, 크기 = 포인트 크기, 긴 변이 1280 을 넘으면 비율로 줄임)
   → `SCScreenshotManager.captureImage`. JPEG 품질 0.8 로 메모리에서 인코딩한다. 디스크에 쓰지 않는다.
   `scale_factor = 창 포인트 너비 / 이미지 픽셀 너비` 를 revision 에 둔다.
8. **revision.** `app_state` 마다 새 revision id 를 만든다. 앱마다 마지막 revision 하나만 둔다. 표: `번호 → (NodeHandle, 경로, 역할, 제목)`.
9. **stdio 서버.** 프레임은 Desktop 의 `browser-mcp/frames.ts` 와 같은 줄 단위 JSON(한 줄 최대 8 MiB)이다.
   첫 요청은 `hello { api_version }` 이고 서버는 `{ api_version }` 으로 답한다. 다르면 서버가 오류로 답하고 끝난다.
10. **문서.** 이 문서의 "결과"에 실제 앱 3개(TextEdit, Finder, Safari)의 글 길이와 소요 시간을 적는다.

## 계약

요청(줄 하나):

```json
{"id": 1, "method": "request", "params": {"deadline_unix_ms": 0, "thread_id": "…", "turn_id": "…",
  "request": {"type": "app_state", "app": "TextEdit", "full": true}}}
```

| `request.type` | 필드 | 응답 `result` |
| --- | --- | --- |
| `list_apps` | 없음 | `{ apps: [AppInfo] }` |
| `app_state` | `app`, `full?` | `{ app: AppInfo, revision, text, image?: { mime: "image/jpeg", base64, width, height } }` |

- 오류 응답: `{"id": 1, "error": {"code": "<이름>", "message": "…", "detail": {…}}}`.
- S1 의 오류 이름: `needs_permission{missing:[…]}`, `app_not_found`, `ambiguous_app{candidates}`, `no_window`, `locked`, `timeout`, `not_supported`.

### 글 형식

```text
Window: "Untitled", App: TextEdit.

1 window Untitled
  2 toolbar
    3 button Bold, Help: …
  4 text area, Value: "Hello" (focused, settable)
Focused: 4
```

- 줄 = `<공백 2칸 × 깊이><번호> <역할 짧은 이름> <제목>` + `, Description: …`, `, Value: "…"`, `, Placeholder: …`, `, URL: …` +
  상태 괄호 `(selected, disabled, expanded, collapsed, focused, settable)` + `, Actions: …`(기본 press 제외).
- 역할 짧은 이름은 `AX` 접두사를 빼고 낱말로 나눈다(`AXTextArea` → `text area`).
- 잘린 값은 끝에 `…[truncated]` 를 붙인다.

## 시험

| 종류 | 내용 |
| --- | --- |
| 단위(가짜 port) | 가지치기 9단계 각각, 단계 순서, 번호가 깊이 우선이고 1부터, 한도 초과 시 잘림 표시, 비밀번호 칸 값이 글에 없음 |
| 단위 | 앱 풀기 순서(경로/번들/이름), 중복 번들 → `ambiguous_app`, Spotlight 실패 → 실행 중 앱만 |
| 단위 | 크기 규칙: 2x 화면 1600×1000 pt 창 → 1280×800 px, scale_factor 1.25. 1x 화면 800×600 → 800×600, 1.0 |
| 계약 | `hello` 버전 불일치 → 오류 후 종료, 8 MiB 초과 줄 → 오류, 지난 기한 → `timeout`, 알 수 없는 type → `not_supported` |
| macOS 수동 | TextEdit, Finder, Safari, Electron 앱 1개에서 `app_state` 글과 그림. 결과 절에 기록 |

- `cargo test -p akra-computer-use` 는 macOS 없이 돈다(가짜 port). macOS adapter 시험은 `#[cfg(target_os = "macos")]` + `#[ignore]` 로 두고 수동으로 돌린다.
- 구조나 공개 이름을 바꾸면 `cargo test --locked --test architecture_boundaries` 도 돌린다.

## 함정

- AX 호출은 메인 스레드가 아니어도 되지만, AppKit(NSWorkspace) 일부는 메인 스레드를 요구한다. 서버는 전용 스레드 하나에서 요청을 차례로 처리한다.
- `AXUIElementRef` 는 프로세스가 죽으면 무효가 된다. 모든 AX 호출 결과에서 `kAXErrorInvalidUIElement`, `kAXErrorCannotComplete` 를 오류 값으로 바꾼다.
- Retina 원본을 보내지 않는다. 토큰이 4배가 된다.
- 창이 다른 Space 에 있거나 최소화되면 캡처가 빈 그림일 수 있다. 그때는 `image` 를 빼고 글만 준다.

## 완료 기준

- [ ] `cargo test -p akra-computer-use` 가 macOS 없이 통과한다.
- [ ] `akra-gateway desktop-computer-use` 에 손으로 줄을 넣어 `list_apps`, `app_state` 응답을 받았다(결과 절 기록).
- [ ] 구조 시험이 `domain` 의 `objc2` import 를 막는다.
- [ ] 스크린샷은 디스크에 남지 않는다.
