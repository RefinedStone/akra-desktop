# 웹 실행기와 Tunnel의 소유권

[#3529](https://github.com/RefinedStone/akra-desktop/issues/3529)의 회귀 기준과
[독립 Web Runtime 설계](https://github.com/RefinedStone/akra-desktop/issues/3528)의 경계를 기록한다.

## #3529의 기존 Desktop 소유권 기준

| 주체 | 정상 동작과 제어 권한 | Desktop 종료 또는 연결 장애 |
| --- | --- | --- |
| 저장소 커널과 Gateway | 커널이 작업, 스레드, 실행 결정과 결과를 관리한다. Gateway가 로컬 제어와 역방향 RPC를 전달한다. 현재 드라이버 등록은 로컬 Codex upstream을 연 뒤에 사용할 수 있다. | Desktop이 닫혀도 Gateway는 자체 수명을 유지한다. 드라이버 연결이 사라지면 그 연결의 등록과 대기 RPC가 정리된다. 작업과 전송 기록은 저장소에 남는다. |
| Desktop의 웹 드라이버 | ChatGPT 프로필과 페이지를 열고 브라우저 임대를 확인한다. 현재 등록된 로컬 드라이버가 페이지 요청을 받는다. | Desktop은 위임 드라이버, 창, 브라우저 연결과 자신이 획득한 임대를 정리한다. 전송 기록은 남기며 재등록 후 기존 ID를 관측할 수 있다. |
| Desktop이 관리하는 로컬 Tunnel | `ManagedTunnelControl`이 선택한 홈과 client state directory에 맞춰 관리 IPC를 연결한다. 시작 성공 시 그 프로필의 복구 의도를 저장한다. 명시적 중지는 먼저 복구 의도를 지운다. 잠금 또는 절전 중에는 자동 복구를 보류한다. | Desktop은 복구 감시와 관리 IPC를 닫는다. 종료 과정에서는 Tunnel 중지 요청을 보내지 않는다. 기존 복구 의도는 다음 기동에서 사용할 수 있다. 관리 IPC 종료만으로 client 프로세스의 상태를 판단하지 않는다. |
| 외부 Tunnel launcher | 자신의 client와 브라우저 임대를 관리한다. Desktop은 외부 소유 상태를 관측할 수 있다. | Desktop 종료는 launcher의 소유권을 변경하지 않는다. 복구에는 현재 소유자의 권한을 적용한다. |
| 원격 Tool Host | 사용자가 선택한 connector에서 도구를 제공한다. Web Host의 페이지 제어 권한과 로컬 Tunnel 관리 권한은 별도다. | 로컬 Desktop이 원격 도구 호스트를 시작하거나 중지하지 않는다. 상태는 해당 연결에서 별도 확인한다. |

이 기준의 Desktop 조립과 종료는 [Desktop main](../../desktop/src/main/index.ts)에서 시작했다.
[관리 IPC](../../desktop/src/main/managedTunnelControl.ts),
[위임 드라이버](../../desktop/src/main/delegatedChatDriver.ts),
[Gateway 등록](../../src/adapter/inbound/gateway/session.rs),
[요청과 연결의 대조](../../src/adapter/inbound/gateway/delegation.rs)가 각 자원의 수명을 관리한다.

## 독립 실행기의 계약

- 저장소 커널과 application은 작업, 스레드, 실행 위치와 사용자의 결정에 대한 권한을 갖는다.
  `InteractiveTurnRuntimePort`는 일반 대화 실행을 맡는다. `ChatPageDriverPort`는 웹 전송과
  관측, 중단, 페이지의 승인 처리를 맡는다. Web Host는 core의 `PagePort`를 브라우저에 연결한다.
  인스턴스 조립은 composition에 둔다. 현재 [PoC Shim](../plan/37-chatgpt-thread-mirror-poc.md)의
  대화 조회 및 호환 경로는 이후 단계에 인계한다.
- 사용자 단위 서비스는 Web Host 시작, 종료, 등록과 재접속을 맡는다. Web Host는
  브라우저 임대와 페이지를 관리한다. 로컬 Tunnel 관리자는 Akra가 명시적으로 시작한 프로필의
  운영과 복구를 맡는다. 브라우저 임대, Tunnel 관리 잠금, 저장소 쓰기 잠금은 각 자원에 적용한다.
  소유자가 살아 있으면 경합을 반환한다. 장애 뒤 새 소유자를 등록할 때는 이전 세대의 응답을 거절한다.
- 각 요청에 안정적인 요청 ID와 저장소, 스레드, 실행 위치를 연결한다. 페이지 쪽 응답은
  요청 ID와 등록 세대를 함께 대조한다. 같은 ID의 두 번째 요청은 앞선 기록을 조회한다.
  관측 결과에는 페이지, 대화 기록 또는 검증한 호스트 결과 등 출처를 담는다.
- 미지원, 로그인 또는 계정 확인 필요, 소유권 경합, 전송 결과 불명은 각각 호출자에게 알려 준다.
  결과가 불명인 요청은 같은 ID로 관측한다. 원격 connector의 도구 호출 관측만으로는
  작업의 완료나 게시를 승인할 수 없다.
- 일반 대화의 전송 허용과 텍스트 위임의 전송 허용은 각 경로에서 확인한다.
  관리형 로컬 Tunnel의 시작·중지 권한을 원격 등록 연결에 부여하지 않는다.
  원격 Tool Host는 [Plan 38의 connector 경로](../plan/38-remote-tool-host.md)를 사용한다.

## 사용자 단위 Tunnel 관리 서비스

로컬 실행 관리자(`--akra-runtime-supervisor`)가 자기 프로세스에서 이 서비스를 연다. 서비스는
창을 만들지 않으며 OS 잠금·절전 이벤트를 구독한다. 홈과 client state directory별로 관리 임대를
하나만 유지한다. 클라이언트가 연결을 닫아도 이미 시작한 프로필의 복구 감시는 유지된다.

서비스는 설치 절차가 검증한 동봉 런타임에서만 제어 IPC를 연다. 런타임은 PID와 프로세스
생성 시각을 복구 의도에 연결한다. 같은 프로필의 외부 launcher 소유권과 상태 미확인을 구분한다.
원격 전용 요청에는 로컬 설치·시작·중지 권한이 없다.
Desktop의 기본 관리 경로는 독립 실행기를 통해 이 관리 서비스를 사용한다.

## 독립 Web Host

로컬 실행 관리자는 상속 IPC로 `--akra-web-host` 모드를 열고 `AKRA_WEB_HOST_DESKTOP_DATA`에
Desktop의 데이터 경로를 전달한다. Web Host는 독립된 Chromium 프로필에서 전용 뷰를 열며 같은
프로필의 중복 프로세스를 거절한다. Desktop의 전송 기록은 공유하므로 인수 전의 동일 요청을
재전송하지 않는다. Desktop의 Chromium 쿠키는 호스트에 자동으로 복사하지 않는다. 새 세션의
로그인이 필요한 경우 기존 계정 확인 경로가 로그인 필요 상태를 반환한다.

Web Host는 같은 로컬 Gateway 역방향 RPC에 등록한다. 등록이 거절되거나 연결 세대가 바뀌면
해당 연결의 입력과 결과 콜백을 차단한다. 텍스트 위임의 콜백은 제공된 작업 권한에 묶인다.
PoC 대화의 직접 응답은 같은 드라이버 경계를 사용한다.

## Gateway 로컬 제어 연결

Web Host는 사용자와 권한 프로필 전용 Gateway 소켓의 `/host/akra-control`에 연결한다.
`akra/delegationDriver/register` 요청은 `role: "webHost"`와 `protocolVersion: 1`을 보낸다.
등록이 성공하면 Gateway가 연결 세대를 반환한다. 같은 프로필의 기존 드라이버가 접속 중이면
새 등록을 거절한다. 연결이 닫히면 해당 세대의 등록과 대기 중인 응답을 정리한다.

`akra/gateway/control/status`는 드라이버 등록, Codex 가용성, 계정 식별 정보와 대화 기록의 인증
의존성을 각각 반환한다. Codex 실행 파일을 복구한 뒤 Gateway를 다시 시작할 수 있다.
Gateway는 시작할 때 미완료 웹 턴의 관찰을 재개한다. Web Host가 다시 등록되면 같은 턴 ID의
결과를 조회한다. 요청을 다시 보내지 않는다.
기존 Codex 요청은 일반 relay 연결을 사용한다. 제어 연결에서 Codex 요청을 보내면 재시도
가능 오류를 반환한다. 위임 결과와 진행 콜백은 현재 등록과 기존 커널의 작업 토큰으로 검사한다.

### 계정에 묶인 턴 중단

Web Host는 프로필마다 고정된 ID를 `web-host-owner/web-host-id`에 두고 등록할 때 `boundStopHostId`로 알린다.
이 ID는 연결마다 바뀌는 등록 ID와 다르므로, Web Host를 다시 시작해도 이전 턴을 멈출 수 있다. 이 필드를 모르는
Gateway가 등록을 거절하면 Web Host는 필드 없이 다시 등록한다. 그때는 아래 기능이 꺼진다.

실행 계정이 정해진 턴은 전송할 때 `Web Host ID · 계정 지문 · 대화 · 턴` 범위에 묶인다. 그 뒤에는 같은 범위를 담은
`stopBound`만 그 턴을 멈춘다. 이 요청은 15초 뒤에 만료된다.

- 페이지 안의 스크립트가 자기 계정을 조회한다. 이어서 같은 작업 안에서 계정, 취소 표시, 만료, 대화 URL, 요청 표식과
  중단 버튼을 확인하고 클릭한다. 확인과 클릭 사이에는 `await`가 없다. 하나라도 다르면 클릭하지 않는다.
- 사용자가 페이지를 가져가거나, 컴퓨터가 잠들거나, 등록이 끊기면 남은 클릭을 취소한다.
- 중단은 페이지를 새로 열거나 이동하지 않는다. 열린 승인 확인 창은 그 턴의 카드일 때만 닫는다.

**접수와 확인은 다르다.** Core는 클릭을 접수한 뒤 페이지에서 턴이 끝난 것을 볼 때만 `stopped`로 답한다. Akra는 그 답이나
이어서 본 페이지의 종료만 "사용자가 멈춤"으로 기록한다. 만료 전에 끝을 보지 못하면 `unconfirmed`이다.
`approval_cancelled`, `unconfirmed`, `replayed`는 끝났는지 모르는 상태로 남긴다. `stale`, `expired`, `denied`나 잃어버린
답은 같은 범위로 최대 다섯 번 다시 시도한다. Core는 턴마다 클릭을 한 번만 허용하므로 다시 시도해도 두 번 누르지 않는다.
어떤 경우에도 이전 `stop`으로 바꿔 보내지 않는다. 종료를 확인하지 못한 턴은
페이지를 계속 차지한다. 다음 전송은 그 턴이 끝나거나 10초 동안 실행 표시가 없을 때 시작한다.

**남은 한계**

- 실행 계정이 정해지지 않은 턴, 이전 버전이 보낸 턴과 위임 작업은 `jobId`만 받는 이전 `stop`을 쓴다.
- 승인과 관찰 요청은 범위를 받지 않는다. 범위를 버리고 전달하지 않고 거절한다.
- 계정 확인은 페이지가 받은 `/api/auth/session` 응답이다. ChatGPT 서버가 중단을 처리하는 순간의 계정은 Akra가 볼 수 없다.
- 격리된 시험으로 확인했다. 실제 ChatGPT 계정의 턴으로는 아직 확인하지 않았다.

## 실행기 인수와 종료

Desktop과 CLI는 같은 사용자 프로필 전용 런타임 연결을 사용한다. 실행기는 독립 Web Host를
시작하고 로컬 Tunnel의 복구 감시를 유지한다. Desktop이 종료돼도 실행기는 유지된다.
재접속한 클라이언트는 실행기 PID, Web Host PID, 등록 상태를 조회할 수 있다.

Windows와 macOS 패키지는 실행기와 선행 검증을 통과한 Gateway 및 Tunnel 번들을 포함한다.
독립 Tunnel 관리에는 `desktopManagedOwnershipVersion: 1`이 필요하다. 프로필이 외부
launcher 소유로 표시되면 실행기는 그 프로필의 프로세스를 중지하지 않는다.

```text
akra web-runtime start <설치된 Desktop 실행 파일의 절대 경로> <Desktop 데이터 디렉터리의 절대 경로>
akra web-runtime status
akra web-runtime tunnel-status
akra web-runtime shutdown
```

Desktop의 위임 설정은 기존 경로에 저장한다. 새 브라우저는 자체 Chromium 저장소를 사용하고
이전 프로필은 원래 경로에 보존한다. 인수가 거절되면 기존 등록과 기록을 보존한다.
이전 Desktop으로 되돌리려면 같은 사용자 프로필에서 실행기를 명시적으로 종료한 뒤 이전
설치를 연다. 진행 중인 작업은 실행기를 종료하기 전에 상태를 확인한다.

## ADE 종료와 재접속 (#3720)

ADE와 CLI의 새 ChatGPT 목표는 모두 `goal/plan`을 사용한다. Gateway는 현재 계정과 Web Host
등록을 확인하고 첫 전송 전에 실행 계정을 저장한다. 이 확인에 실패하면 예전 `goal/control`
방식으로 우회하지 않는다. 계획 접수 뒤에는 창이 하나도 없어도 준비된 독립 실행기가 승인 범위에서
다음 단계를 처리한다. 준비되지 않은 호스트, 사람의 승인이나 확인이 필요한 작업은 기다린다.
다시 접속할 때는 **기존 대화와 목표의 기록**을 확인한다. 같은 작업을 새로 요청하지 않는다.
독립 실행기가 있는 목표 지원 호스트에서 일반 대화도 첫 전송 전에 확인된 계정을 고정한다.
이전 URL만 있고 당시 계정을 확인하지 못하는 대화는 준비 완료로 표시하지 않는다. 이 경우
로그인 상태를 확인하고 새 대화에서 목표를 시작한다. 같은 호스트의 빈 대화로 명시적 인계 시
기존 목표의 계정을 대상 대화에 함께 저장하고 실제 전송 직전에 현재 실행 계정을 다시 확인한다.

- 창을 닫으면 해당 창이 맡은 내장 브라우저의 실행 중인 대화·응답 대기, 화면 조작 요청,
  외부 CLI의 처리 중인 요청·승인 대기, 열려 있는 터미널과 메모리에 남은 예약 입력을 경고한다.
  미전송 예약은 일시 중지 상태도 포함한다. 숨기면 유지되지만 창을 닫으면 목록이 지워진다.
  본문·첨부는 종료 검사로 보내지 않고 개수만 전달한다. 단순히 CLI와
  짝을 맺은 것만으로는 경고하지 않는다. 종료 시 창별로 묶어 모든 작업 종류와 건수를 표시한다.
  단순히 브라우저 탭이 열려 있거나 별도 Web Host에서 일하는 경우에는 경고하지 않는다.
- 취소하면 창과 작업을 유지한다. Windows·macOS에서 트레이 아이콘을 준비할 수 있으면
  창을 숨기고 아이콘 메뉴에서 다시 열 수 있다. 화면 요청 응답은 지연될 수 있다.
  숨기면 외부 CLI의 화면 연결을 끊으며 대기 중인 외부 CLI 작업도 끝난다. Vault를
  다시 잠근다. 트레이는 절전·권한 제한을 해제하거나 자동으로 승인을 대신하지 않는다.
- Electron userData 폴더마다 앱 하나만 실행한다. 앱을 다시 켜면 새 프로세스는 바로 끝나고, 이미 열린
  앱이 트레이로 숨긴 창을 다시 보이거나 마지막에 쓴 창을 앞으로 가져온다.
- 실제 종료는 해당 창의 브라우저 연결·터미널을 정리한다. 재접속해도 종료된 셸을 복구하거나
  전송 여부가 불분명한 브라우저 동작을 반복하지 않는다. OS 강제 종료는 대화 상자를 보장하지 않는다.

## 작업에 연결한 웹 대화

로컬 제어 연결의 `akra/web-conversation/submit`은 새 대화에서 저장소 작업 ID와 절대 경로를
확인한다. 후속 요청은 기존 스레드 ID를 사용한다. 같은 요청 ID와 입력을 재전송하면 저장된
턴을 반환한다. 요청 ID를 다른 입력이나 스레드에 재사용하면 거절한다.

도구 호스트를 사용하려면 `approvalHandoff: "chatgpt_poc"`를 지정한다. 승인 요청이
생기면 `read`가 `pendingApproval`과 남은 시간을 표시한다. 기존 ChatGPT PoC 화면에서
같은 스레드를 열어 승인하거나 거절한다.

로컬 제어 연결에서 `akra/web-conversation/request-approval`에 스레드·턴·승인 ID와
`allow_once` 또는 `deny`를 보내면 Web Host가 OS 확인 창을 연다. 확인 창을 승인하면
같은 계정과 등록에서만 해당 결정을 클릭한다. 클릭 의도와 결과를 턴에 저장한다.
Gateway 재시작 전 결과가 기록되지 않은 클릭은 결과 불명으로 표시하고 다시 누르지 않는다.

### CLI에서 연결하고 읽기

`akra web-runtime status`로 실행기를 찾는다. 실행기가 없으면 위의 `akra web-runtime start`
명령에 설치한 실행 파일과 기존 Desktop 데이터 경로를 지정한다. `start-web`으로 같은
프로필의 Web Host를 시작한다. `akra web status`와 `akra web-runtime account`로 준비
상태를 확인한다. 로그인해야 하면 `akra web-runtime manual`을 실행한다.

작업이 존재하는 저장소의 절대 경로와 작업 ID를 준비한다. 아래 예제를 요청 파일에 저장한다.

```json
{
  "requestId": "task-42-initial-001",
  "target": {
    "mode": "new",
    "workspace": "C:/dev/example",
    "taskId": "T-42",
    "toolHostId": null
  },
  "prompt": "이 작업의 변경 내용을 설명해 주세요."
}
```

```text
akra web submit request.json
akra web describe
akra web read <thread-id>
akra web watch <thread-id> <turn-id> 60
akra web interrupt <thread-id> <turn-id>
akra web request-approval <thread-id> <turn-id> <approval-id> allow_once
```

응답 지연 뒤에는 같은 요청 파일과 요청 ID로 접수 결과를 다시 받을 수 있다. 턴 ID를 받았다면
`read` 또는 `watch`로 상태를 읽는다. 새 턴을 시작하려면 새 요청 ID를 사용한다.
기존 스레드에 후속 턴을 보낼 때에는 `target`에 `mode: "existing"`과
`threadId`를 쓴다. 도구 호스트를 선택한 요청은 `approvalHandoff: "chatgpt_poc"`를 함께 보낸다.

`watch`는 같은 턴의 상태 변화를 JSON 한 줄씩 반환한다. 연결이 돌아오면 최신 상태를
다시 읽는다. `delivery`는 접수, 전송 확인, 전송 결과 불명, 미전송을 구분한다.
MCP Hub에는 Web Host와 Tunnel 관리, 웹 승인 응답을 제공하지 않는다.

`akra/web-conversation/read`는 대화 내용, 공급자, 작업 ID, 저장소, 선택한 도구 호스트 및
턴 상태를 반환한다. 전송 의도를 기록한 턴에는 해당 Web Host의 등록 ID도 포함한다. 원격
도구를 선택하면 실행 경로는 비어 있으며 작업의 저장소 경로는 별도로 남는다.

턴의 도구 호출 기록에는 `chatgptExecutionUnverified`가 표시된다. 일치하는 로컬
Tunnel 관측이 있으면 `localAdvisory`를 참고 정보로 반환한다. 원격 호출에는
로컬 관측을 붙이지 않는다. 작업 검증은 해당 저장소와 소스에 연결한 별도의 호스트 증거를 사용한다.

`akra/web-conversation/interrupt`는 스레드 ID와 턴 ID를 모두 확인한다. 다른 스레드의
턴은 중단할 수 없다. 웹 대화는 steer와 fork를 지원하지 않는다. 선택한 connector를
삭제하거나 그 신원을 바꾸면 후속 전송을 거절한다. 기존 PoC 화면은 같은 대화 저장소를 읽는다.

## 회귀 시험과 이후 인수

아래 명령은 모델 요청이나 실제 계정 없이 기존 동작을 확인한다.

```sh
npm --prefix desktop run build
node --experimental-strip-types desktop/test/e2e/desktop-exit.mjs
node --experimental-strip-types desktop/test/e2e/chatgpt-goals.mjs
cargo test --locked --lib ade_exit_keeps_the_owner_clock_and_restores_both_turns_without_resending
node desktop/test/fixtures/independent-web-host.mjs
node desktop/test/fixtures/web-host-kill-recovery.mjs
npm --prefix desktop run test:delegated-chat-window
cargo build --locked --bin akra --bin akra-gateway
node desktop/test/fixtures/gateway-local-control.mjs target/debug/akra-gateway
node desktop/test/fixtures/runtime-handoff.mjs target/debug/akra-gateway --rollback --desktop-window
cargo test --locked --lib local_control_registers_replaces_and_fences_drivers_without_codex
cargo test --locked --lib common_web_conversation_port
npm --prefix desktop test -- test/tunnelUserService.test.ts test/managedTunnelControl.test.ts test/delegatedChatDriverLifecycle.test.ts test/delegatedChatController.test.ts
cargo test --locked --lib delegation_driver_registration_and_replies_are_connection_bound
cargo test --locked --lib delegation_lost_submit_ack_is_observed_without_resend_and_result_survives_restart
cargo test --locked --lib kernel::kernel_host::simulation
cargo test --locked --test architecture_boundaries -- --exact web_execution_stays_outside_kernel_and_domain only_composition_imports_the_chatgpt_shim_host
```

Desktop 시험은 격리 홈과 가짜 워커에서 종료 시 IPC 연결이 닫히고 중지 없이 복구 의도가 남는
동작을 확인한다. 페이지 fixture는 같은 요청 ID를 재전송하지 않는지 확인한다. Gateway 시험은
기존 소유자의 등록을 유지하고, 전송 응답을 잃은 뒤에도 같은 요청 ID와 결과가 살아 있는지 확인한다.
구조 시험은 커널과 도메인의 직접 브라우저 참조와 Shim 조립 위치를 검사한다. 커널 시뮬레이션은 기존 실행 불변식을 검사한다.
Windows에서는 Gateway 시험 실행 파일 경로에 `.exe`를 붙인다.

Windows 교차 클라이언트 시험은 Desktop이 닫힌 상태에서 결과가 저장되는지 확인한다. 가짜
Web Host가 전송 응답을 반환하기 전에 Gateway를 강제 종료한다. 다시 시작한 Gateway가 기존
요청을 한 번만 전송한 기록을 유지하는지 확인한다.

```powershell
node desktop/test/fixtures/web-client-handoff.mjs target/debug/akra.exe target/debug/akra-gateway.exe
```

S1–S4에서는 Desktop 종료 후에도 관리형 Tunnel의 복구 감시와 같은 Web Host가 지속되는지
확인한다. S5–S8에서는 같은 작업·스레드에 연결된 실행 제어, 사람의 승인, 관측과 검증의 출처를
확인한다. S9에서는 설치본에서 관찰자가 없는 상태의 진행과 장애 복구를 확인한다.
