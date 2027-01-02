# R7: 전체 화면 TUI 제거 이후의 운영 경로 (#3554)

[R6](tui-r6-removal.md)에서 전체 화면 진입점은 제거했습니다. 이 문서는 남아 있는 호출자와
운영 경로를 구분합니다. 이 변경은 설치판 배포가 아니며 기존 기록·설정의 형식은 바꾸지 않습니다.

## 제거·유지 근거

| 후보 | 결정과 이유 |
| --- | --- |
| `AppCommand::CreateGatewayConversation` | 제거. 배포용 Core에서는 효과 없이 반환했고 예전 TUI의 테스트용 매핑밖에 없었습니다. 공개 Rust 열거형의 variant였으므로 이를 직접 참조하던 소스에는 호환 변경입니다. 별도 Gateway 명세와 저장 레코드에는 직렬화하지 않아 기존 데이터를 변환하지 않습니다. 테스트는 가짜 Gateway의 빈 대화 요청을 직접 실행해 늦은 응답이 다른 대화의 선택을 덮지 않는지 계속 검사합니다. |
| 예전 TUI 부팅 조립 | 제거. 현재 [Gateway 커널 조립](../../src/composition/production.rs)을 격리한 저장소에서 직접 검증합니다. 구형 런타임과의 잠금·승인/검증 소유권 회귀용 fixture는 테스트에서만 유지합니다. |
| `__gateway-app-server-relay` | 유지. [CLI 대화 생성·조회](../../src/adapter/inbound/cli/kernel.rs)가 [Gateway 대화 연결](../../src/composition/production/gateway_threads.rs)을 열 때 실행하는 stdio 중계입니다. 과거 TUI의 daemon 탐색 및 시작 연결은 제거했습니다. |
| `__gateway-daemon` | 유지. [Gateway 기동](../../src/composition/production/gateway_startup.rs)은 별도 바이너리가 없으면 일체형 npm 바이너리를 내부 데몬으로 다시 실행합니다. 명시적 바이너리나 같은 디렉터리의 Gateway가 있으면 그 파일을 사용합니다. |
| 명세·기록·기존 잠금과 설정 | `KernelCommand`, `KernelEvent`, 기록/재생, 기존 `[tui]` 설정의 읽기, 구형 프로세스가 보유한 잠금에 대한 거절은 유지합니다. 레코드·설정 이관은 필요하지 않습니다. |
| `tests/tui_terminal_disconnect.rs` | 신뢰된 Dev After-Merge 계획기가 삭제된 test 경로까지 선택하는 동안 이름을 유지합니다. 실제 시험은 제거된 명령이 손상된 프로필에서도 시작·쓰기 없이 거절되는지만 확인합니다. |

## 새 환경에서 시작하고 복구하기

임시 `AKRA_HOME`과 별도 작업공간에서 확인하세요. 아래 `<workspace>`는 선택한 저장소의 실제 경로입니다.
실서비스에서 아래 시작 명령은 데몬을 실제로 실행합니다.

1. [한국어 운영 진입점](../ko/reference/current-product.md)과 [English operator contract](../reference/current-product.md)를
   따라 `akra`, `akra describe --json`으로 설치본의 도움말과 명세를 봅니다. 인자 없는 `akra-gateway`는
   도움말이 아니라 포그라운드 데몬입니다. 최상위 시작·종료는 `akra gateway --help`에서 확인합니다.
   명령의 기본은 JSON이며 선택한 저장소의 사람이 읽는 진단은 `akra doctor <workspace> --human`을 사용합니다(#3718).
2. `akra gateway start --json`은 데몬 하나를 시작하거나 재사용합니다. `akra gateway stop --json`은 안전할 때만
   멈춥니다. 유휴·재사용·잠금 조건은 [Gateway 계약](../reference/current-product.md#kernel-json-cli)을 따릅니다(#3719).
3. `akra kernel thread create_thread --workspace <workspace> --json`은 빈 Codex 대화를 만듭니다.
   `--model`과 `--effort`를 함께 주면 새 대화의 초기값만 선택합니다. 결과가 `unknown`이면 다시 생성하지 말고
   `akra kernel thread list_threads --workspace <workspace> --json`으로 같은 작업공간에서 대화를 찾은 뒤
   `akra kernel thread read_thread --thread-id <id> --workspace <workspace> --json`으로 확인하세요.
   목표는 빈 대화와 달리 같은 Gateway 프로필에서 `akra kernel goal status <goal-id> --json`으로 확인합니다.
   목표 조회에 `--workspace`를 붙이거나 대화 ID를 목표 ID 대신 쓰지 않습니다(#3722).
4. 작업 위임의 범위·중요한 판단은 목표와 기록으로 남깁니다(#3721). Desktop을 닫아도 Gateway가 맡은 작업은
   이어갈 수 있지만, Desktop/브라우저에 종속된 작업은 종료 전 실제 영향이 있을 때 경고합니다(#3720).
   대화·승인·목표 수정과 병렬 운영의 지원 액션은 Desktop 및 명세에 나타나는 명령만 사용하세요.
5. 저장소 커널 명령의 수신과 작업 성공을 구분합니다. 커서와 작업 ID는 저장소별로 해석하므로,
   원래 요청과 같은 저장소를 `akra kernel history --after <sequence> --workspace <workspace> --json`과
   `akra kernel operation <op-id> --workspace <workspace> --wait --json`에 지정합니다.
   이 장부는 위 빈 대화나 목표 조회의 대체 수단이 아닙니다. 확정된 거절은 재전송해도 같은 결과입니다.
   저장소 커널 응답만 불확실하다면 해당 저장소에서 상태를 먼저 확인하고, 재시도 조건이 허용할 때만 동일 요청·멱등 키를 재사용합니다.

병렬·이슈·PR·로그·워크트리의 지원 조회와 쓰기 경계는 `akra describe --json`에서 확인합니다(#3723).
이슈 공유본은 정책 및 마스킹을 적용한 초안과 수동 게시 인계를 지원합니다. 선택한 Web Host 턴의
중단은 [계정에 묶인 턴 중단](../reference/web-runtime-ownership.md#계정에-묶인-턴-중단)을 따릅니다(#3787).
기존 대화 모델·추론 변경(#3786)과 신뢰된 CLI 직접 게시(#3788)는 아직 별도입니다.
