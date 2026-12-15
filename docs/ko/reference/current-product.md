# 현재 제품 및 운영 계약

[English](../../reference/current-product.md)

이 문서는 `prerelease`에 구현된 동작의 canonical reference입니다. 게시된 배포판의 제공 범위는
별개이며 코드·UI·검증·배포 경계는 [제품 상태](product-status.md)에서 확인합니다. 미래 작업은 제안
상태를 명시한 문서에 두며 이 문서에 섞지 않습니다.

## 제품 형태

- Akra ADE는 공식 `codex app-server` interface 위에 만든 native-first Rust client입니다.
- Alternate-screen fullscreen TUI가 기본 화면입니다. 앱이 소유하는 transcript viewport 하나가
  대화 이력, streaming row, tool card, overlay, status, composer를 함께 담당합니다.
- Agent text는 app-server state에서 raw Markdown으로 유지하고 TUI projection 경계에서 렌더링합니다.
  fenced code delimiter와 language label은 대화 본문으로 표시하지 않습니다.
- 제출된 운영자 prompt는 `›` 표식 하나만 둔 낮은 명도의 full-width compact card로 표시합니다.
  별도의 `You:` label row를 쓰지 않고 줄바꿈 뒤에도 같은 surface를 유지하며, interaction chrome으로서
  선택되지 않습니다. `Auto Follow-up`처럼 기본값이 아닌 출처는 card 안의 compact inline badge로
  유지합니다.
- `src/core`가 headless app command, effect, completion, event, snapshot을 조정합니다.
- CLI, Admin, Telegram, automation adapter는 planning이나 parallel 정책을 별도로 구현하지 않고
  application service를 공유합니다.
- Akra Desktop(`desktop/`, Electron)은 `akra-gateway`의 클라이언트입니다. 소스에서 실행하는 개발판이며
  네이티브 archive나 npm 패키지에 들어 있지 않습니다.

## 운영 화면

| 화면 | 진입 | 구현된 동작 |
| --- | --- | --- |
| Conversation | `akra tui` | prompt 작성, turn streaming, approval 검토, 연속 작업 |
| Diagnostics | `Ctrl+d`, `:diag` | 시작 준비 상태와 blocker 확인 |
| Sessions | `Ctrl+o`, `:sessions` | 세션 검색·이름 변경·재개 또는 새 draft 시작 |
| Reviews | `:reviews` | 제한된 review center projection 확인 |
| Activity | `:activity [all\|diff\|output\|command\|patch\|…]`, `:act` | 보존된 progressive activity 카드 목록·선택 상세 확인; 줄 번호 unified diff를 표시하며 read/explore와 patch 상세는 실제 대화에서도 펼칠 수 있음 |
| Queue | `:queue`, `:q`, `akra queue` | 승인된 head, proposal, skip, receipt 확인 |
| Planning | `:planning`, `:planning-init` | planning 변경 staging·검증·승격 |
| Directions | `:directions` | direction과 queue-idle 지원 자료 관리 |
| Health | `:doctor`, `:planning doctor`, `akra doctor`, `akra status` | 작성 없이 planning 권한 상태 확인 |
| Configuration | `akra config` | 유효값과 origin 조회, 전역 또는 Git-worktree TOML 설정의 안전한 변경 |
| Parallel | `:parallel`, `:pa` | 자동화 활성화/갱신과 supervisor board 열기 |
| Parallel peek | `:peek` | 활성 병렬 agent 대화 확인 |

전역 키에는 종료 `Ctrl+q`, 새 draft `Ctrl+t`, 현재 inspection을 닫는 `Esc`/`Ctrl+c`가 있습니다.
Modal이 focus를 소유할 때는 전역 키보다 우선할 수 있으며, 표시되는 키 안내는 실제 controller
경로와 일치해야 합니다.

## CLI 출력과 이전 방법

현재 소스에서 `akra`만 실행하면 Gateway를 시작하거나 설정을 만들지 않고 도움말을 출력한 뒤
0으로 종료합니다. 전체 화면 터미널은 `akra tui`로 엽니다. 설치된 구버전의 동작과는 다를 수 있습니다.

- 터미널과 파이프 모두 명령 결과와 오류를 기본 JSON으로 돌려줍니다. 기존 `--json`도 지원합니다.
  명령 앞이나 뒤에 `--human`을 하나 붙이면 같은 결과를 사람이 읽는 형태로 표시합니다.
  MCP 자식 프로세스의 `--` 뒤 인자는 그대로 전달합니다.
- 커널 명령·조회는 Desktop과 같은 명세를 쓰며 기존 결과를 별도 필드로 감싸지 않습니다.
  `web watch`는 이벤트마다 JSON 한 줄을 출력합니다. 진단과 확인 문구는 stderr로 보냅니다.
- 기존 텍스트 보고서(`doctor`, `status`, `config`, `planning-recovery` 등)를 읽는 스크립트는
  `akra config path --human`처럼 호출하거나 stdout의 `{ok, exit_code, text}`를 사용하세요.
  보고서 생성 전 실패하면 `error.message`와 종료 코드 1을 반환합니다. 데몬·TUI는 보고서가 아닙니다.
- `akra describe`에서 입출력 명세와 `cli_output`의 종료 코드·재시도 조건을 확인하세요.
  조회 성공은 작업 성공이 아닙니다. 결과가 불명확한 대화 생성은 자동 재시도하지 않습니다.
  멱등 키가 있는 요청의 영수증을 잃었다면 상태를 확인한 뒤 같은 요청·키로만 복구하세요.
  거절이 확정됐다면 같은 키로는 거절만 재생됩니다. 재전송이 허용된 경우에만 조건을 충족하고
  새 키를 쓰세요. 예를 들어 busy로 거절된 프롬프트는 스레드 활동이 끝난 뒤 다시 보냅니다.

## Shell 명령 registry

원본 registry는 `src/adapter/inbound/tui/app/inline_shell_commands.rs`입니다.

```text
:diag
:parallel [off]
:peek
:activity [all|diff|output|command|patch|mcp|plan|reason|agent|terminal|token|guardian|moderation|unknown]
:sessions
:reviews
:queue
:directions
:turns <positive|infinite|off>
:stop
:model [default]
:view [simple|medium|detail]
:language [english|korean]
:think <none|minimal|low|medium|high|xhigh|max|default>
:planning [doctor]
:doctor
:reset <queue|directions|all>
:new
:help
```

`:model`은 `모델 → 추론` 순서의 단계형 선택기를 엽니다. 실제 활성 provider만 표시하고,
선택한 모델이 지원하는 추론 수준과 그 추천값만 보여 줍니다. OpenAI 목록은 GPT-5.6 Sol,
Terra, Luna로 시작하며 GPT-5.6 행에는 `max`가 있고 `minimal`은 없습니다.

초기 interactive 기본값은 GPT-5.6 Sol과 `medium` effort입니다. `:model`, `:think`는 현재 선택을
즉시 바꾸고 다음 새 thread의 기본값을 전역 설정에 저장합니다. 활성 thread에는 선택한 model과
effort도 독립적으로 남깁니다. Akra 저장 options가 없는 기존 또는 외부 thread를 다시 열 때는 새 전역
값을 적용하지 않고 app-server에 두 필드를 unset으로 보냅니다. 계층 파일 계약과 CLI는
[설정 참조](configuration.md)를 참고하세요.

`:turns`는 단일 세션 auto-follow를 제어합니다. Parallel 자동화는 별도의 명시적 opt-in입니다.
`:stop`은 활성 app-server 세션을 중지하고 parallel epoch를 닫으며 두 continuation 경로를 모두
해제합니다. 이후 `:parallel`은 parallel continuation만 다시 활성화합니다.

## 로컬 Gateway 시작과 종료

ADE와 실행이 필요한 CLI 명령은 현재 프로필의 Gateway를 시작하거나 재사용합니다.
도움말, 단순 조회, 저장 명령은 데몬을 띄우지 않습니다. 원격 대상을 로컬 데몬으로 대신하지 않습니다.

- `akra gateway start --json`: 연결 주소와 재사용 여부(`reused`)를 반환합니다.
- `akra gateway stop --json`: 잠금을 반환한 뒤 응답합니다. 이미 종료됐다면 `already_stopped: true`입니다.
  접속, 실행, 승인·재개 대기 또는 복구가 남아 있으면 `gateway_busy`로 거절하며 강제 종료하지 않습니다.
- 30초 간격으로 유휴 여부를 확인합니다. 완전히 유휴한 상태가 10분간 이어지면 자동 종료합니다.
  접속이 끊겨도 실제 쓰기가 끝날 때까지 기다립니다. 복구에 실패하거나 활성 기록을 읽을 수 없으면
  자동 종료와 명시적 종료를 모두 보류합니다. 로컬 Codex가 실행 중이면 스레드를 재개하거나
  턴을 요청하지 않고 로드된 스레드의 상태만 조회합니다. 모두 유휴로 확인된 경우에만 종료합니다.
- Web Host가 전달받은 주소가 현재 프로필의 실제 주소와 일치할 때만 Gateway를 다시 시작할 수 있습니다.
- 확장 목록과 Query는 데몬을 띄우지 않습니다. 등록된 Command와 Job 호출만 시작을 요청할 수 있습니다.

## Turn과 approval 흐름

1. 시작 진단 중에도 입력을 작성할 수 있지만 제출은 준비 상태를 기다립니다.
2. Core는 한 번에 하나의 turn submission만 승인합니다. Accepted dispatch는 정확히 하나의 worker
   effect를 발행하고, TUI가 editor를 비우고 transcript history에 prompt를 추가하도록 허용합니다.
3. `Tab`으로 정확한 활성 turn에 전달할 내용을 확인할 수 있습니다. Core는 correlation된 steer
   worker 하나만 승인하고 provider 확인 전까지 draft를 유지하며 stale completion을 버립니다. 이후
   편집했거나 같은 문구를 다시 입력한 draft는 이전 확인 응답으로 지우지 않습니다.
4. Streaming assistant 출력은 canonical `item_id` row를 제자리에서 갱신합니다. Tool row는 도착
   시점에 추가되므로 늦은 최종 assistant event가 transcript 순서를 바꾸지 못합니다.
5. Typed activity, runtime notice, approval, warning, 펼칠 수 있는 tool card는 같은 fullscreen
   projection을 갱신합니다.
6. Post-turn 평가는 승인된 planning 상태에 따라 continuation을 진행·일시정지·종료합니다.

기본 app-server 실행 profile은 `approval=never`, `reviewer=none`,
`sandbox=danger-full-access`입니다. Main conversation, 재개 thread, hidden planning worker,
parallel worker의 thread/turn 경계가 모두 같은 profile을 사용합니다. Repository-local 설정이 Akra의
process 계약을 몰래 바꾸지 못하도록 project는 app-server 설정에서 계속 untrusted로 표시합니다.
Diagnostics에는 활성 profile이 항상 보이지만, 의도된 기본값 자체를 degraded warning으로 만들지는
않습니다.

Codex 탐색은 spawn 전에 absolute launcher, native interpreter, canonical package script를 계속
고정합니다. Ownership, ACL, repository boundary trust 실패는 기본적으로 startup을 막지 않고
warning으로 남지만 launcher shape, native format, absolute path, package target 검증은 유지합니다.
Mutation 권한이 있는 principal은 permissive하게 허용된 path를 spawn 전에 교체할 수 있습니다.
`AKRA_REQUIRE_TRUSTED_CODEX_EXECUTABLE=1`을 설정하면 이 노출을 차단하는 기존 strict fail-closed
trust boundary를 복원합니다. 값이 없거나 정확히 `0`이면 permissive 기본값을 유지하고, 그 외 값은
잘못된 설정으로 startup을 거부합니다.

제한된 배포는 `AKRA_APP_SERVER_APPROVAL_POLICY`, `AKRA_APP_SERVER_APPROVALS_REVIEWER`,
`AKRA_APP_SERVER_SANDBOX_MODE`로 권한을 낮출 수 있습니다. 이전
`CODEX_EXEC_LOOP_APP_SERVER_*` 이름이 남아 있으면 이름을 바꾸라는 오류로 시작을 멈춥니다. Approval을 다시 켠 경우에만
상호작용 가능한 main conversation이 검토 가능한 명령 또는 제한된 추가 권한 요청에 답할 수
있습니다. `Y`는 한 번 승인하고 `N`/`Esc`는 거부하며 `Enter`는 아무 동작도 하지 않습니다. Timeout,
interrupt, disconnect, 잘못된 payload, 검토할 수 없는 file-change 요청, unattended worker는 모두
fail-closed입니다. 세션 전체 grant는 저장하지 않습니다.

## Planning 계약

- Planning은 `draft -> validate -> promote` 순서를 따릅니다.
- `PlanningTaskRepositoryPort` 뒤의 SQLite가 승인된 task, direction, queue, claim, runtime 권한입니다.
- `.akra/planning/`은 운영자 상세 문서, prompt, staged draft, export, 거부 근거를
  보관하며 task-authority DB가 아닙니다. `.akra/runtime/`은 비공개 잠금, 격리 파일, trace log를 둡니다.
- 저장소 커널 잠금을 잡은 프로세스는 planning을 읽거나 쓰기 전에 #2588 이전의
  `.codex-exec-loop/{planning,runtime,followups}`를 디렉터리 이름 바꾸기로 `.akra/`에 옮깁니다. 두 위치가
  모두 있으면 합치지 않고 멈춥니다. authority store schema 21은 저장된 `.codex-exec-loop/` 경로 접두어를
  schema migration transaction 안에서 한 번 바꿉니다.
- Builtin `next-task`와 내부 continuation은 승인된 queue head만 실행합니다.
- Proposed task는 보이지만 승인 전에는 실행할 수 없습니다.
- Queue-idle 동작은 승인된 direction authority를 따릅니다.
- Admin/API intake는 검증된 `ready` task 하나를 만들며 `in_progress` task를 중단하지 않습니다.
- `akra planning-tool`은 automation caller의 구조화된 list/create/update 경계입니다.
- Desktop에서 선택한 대화 내용을 작업 초안으로 열고 제목·설명·완료 기준을 검토한 뒤 확정합니다.
  새 작업은 `awaiting_user`로 저장하며 초안 열기와 저장은 모델 턴을 시작하지 않습니다.
- 커널 패널의 작업 편집은 완료·취소된 작업도 포함합니다. `list_tasks` 조회는 기존 planning-tool의
  같은 원본 snapshot과 planning revision을 재사용합니다. 수정하지 않은 필드는 보존하고 CAS로
  저장하며, 진행 중 작업의 보호는 호스트에서 계속 검사합니다.
- 저장 응답을 잃으면 원 명령 키와 operation 기록을 읽어 task ID를 확인합니다. 성공 기록에는
  task ID와 planning revision만 남깁니다. 복구는 읽기 전용이며 기록 누락·보존 만료·옛 형식·중단으로
  결과를 확정할 수 없을 때는 미확정으로 유지하고 작업을 다시 만들지 않습니다.
- 작업 상세는 정확한 task ID로 완료·취소 작업의 실행·증거·전달·PR 결과도 조회합니다.
  `task_result`는 기존 원본 snapshot과 authority를 읽고 영속 validation source 및 명시적인
  remediation 연결을 사용합니다. 전달 큐가 정리되어도 PR 연결을 읽으며 제목·브랜치로 작업을
  합치지 않습니다. 관련 작업은 별도로 엽니다. 작업 상태·호스트 검증·작업자 보고·PR 머지와
  외부 이슈 종료 미확인을 구분하며, 누락된 계보·조회 실패·저장소/연결 변경을 숨기지 않습니다.
- Hidden planning worker는 활성 app-server 실행 profile을 상속합니다. Developer 계약은 계속
  planning-only이며 host가 구조화 명령을 검증하고 적용합니다.

Git과 non-Git workspace 모두 `${AKRA_HOME:-~/.akra}/projects/<project>/runtime/planning-authority.db`
아래의 권한 저장소를 사용합니다. Git 저장소는 canonical Git common directory의 private incarnation
marker로 linked worktree를 공유하고 독립 clone을 분리합니다.

## 이슈 자동화 실행

Jira Cloud는 명시적인 Cloud/project/account/저장소 바인딩과 Propose·Native Human Start를
사용합니다. PR 조회 미지원은 Unknown으로 남기며 댓글과 선택적인 상태 전이는 별도 권한을
검사합니다. 실제 TOML 예제와 description 템플릿, 토큰 교체 계약은
[Jira Cloud 이슈 자동화](../../reference/issue-jira-cloud.md)를 참고하세요.
Linear는 저장소 파일이 선택한 팀만 수집하고 같은 Propose·Native Human Start 상한을 사용합니다.
`branchName`은 슬롯 브랜치의 힌트입니다. [Linear 이슈 자동화](../../reference/issue-linear.md)를 참고하세요.

GitHub Projects 보드의 열은 선택 조건이 될 수 있습니다. 진행 단계의 보드 필드 쓰기는 사용자 정책의
`feedback.board_field`가 켠 때만 피드백 일지를 지나 보내며, 본문 쓰기 승인으로는 허용되지 않습니다.
`read:project` 권한이 없어 보드를 읽지 못하면 `board_unavailable`로 남깁니다.
[GitHub Projects 보드 연동](../../reference/issue-projects-board.md)을 참고하세요.

적용 범위는 IA4-1 ([#2551](https://github.com/RefinedStone/codex-exec-loop/issues/2551))의
[PR #2638](https://github.com/RefinedStone/codex-exec-loop/pull/2638)입니다.
각 구현 PR과 부모 체인의 상태는 [plan 28](../../plan/28-akra-issue-automation.md#ia4-조각-상태)에 기록합니다.

이슈 조정기는 중립 실행 port를 통해 기존 작업 지시의 task 계보, worker 세션, PR 검증 사실을 읽고
큐 대기·실행 중·리뷰 중·통합 상태를 이슈 장부에 맞춥니다. 로컬 추적은 원격 이슈 수집과 별도로 돌며,
수집이 꺼져 있어도 기존 작업의 사실을 확인합니다. 사실을 추적하는 것만으로 새 실행·전달 허가를
부여하지 않으며, 해당 행동은 현재 정책·소스·관문·개입 상태를 계속 검사합니다. 반영한 진행은
`issue_execution_progressed`, 최초의 신뢰된 통합은 `issue_integrated`로 기록합니다.

실행·검증·게시 횟수는 분리합니다. 안정된 실행·종료 영수증 식별자로 반복 관측이나 재시작 뒤에도
같은 사실을 두 번 세지 않습니다. 새 실행 영수증은 실행 횟수를, 새 `observe_again` 또는
`queue_recovery` 종료 영수증은 검증 횟수를 올립니다. `budget.max_attempts`는 보완 task를 포함한 구현 시도에 적용하며,
영속 실행 admission에서 검사합니다. 같은 논리 task의 질문에 답해 재개하는 것은 구현 시도를 추가로
차감하지 않습니다. 실행 한도에 도달한 뒤에도 보완이 필요하면 이슈는 `failed`가 되고 사람의 복구
결정을 요구합니다. 게시 횟수는 [외부 피드백(#2552)](../../reference/current-product.md#issue-automation-feedback)의
영속 전송 일지에서 별도로 셉니다.

| 종료 분류 | 실행 대응 |
| --- | --- |
| `rework_needed` | 기존 PR 검증이 실행 한도 안에서 보완 task 생성과 작업 지시 계보 등록을 원자적으로 처리합니다. |
| `observe_again` | 영속 복구 영수증과 새 검증 후속 기록을 등록해 다시 관찰합니다. |
| `queue_recovery` | 원래 멱등 키와 task 연결을 사용해 기존 보완 작업의 큐를 복구합니다. |
| `contract_recovery`, `identity_conflict`, `pull_request_closed` | 사람의 복구 결정을 엽니다. 구현을 자동 재시도하지 않습니다. |

복구는 원본 종료 기록과 관측 revision에 묶입니다. 같은 요청은 기존 영수증과 후속 기록을 재사용하며,
원본 종료 기록과 기존 PR 검증 FSM을 유지합니다. 새 관측 회차에는 별도 식별자를 부여합니다.
검증 복구는 구현 시도를 차감하지 않습니다.

`awaiting_user` task는 현재 질문에 대한 결정 요청 하나를 엽니다. 재개에 필요한 worktree와 세션을
보존합니다. 답변에는 검증된 사람 확인과 비어 있지 않은 공유 답변이 필요합니다. 영속 재개 claim은
질문의 task·세션·thread·worktree·lease generation과 현재 허가를 검사한 뒤 같은 thread로 전달합니다.
새 thread로 대신 시작하지 않습니다. 전송 결과가 불확실하면 `unknown`으로 남기고 자동 재전송하지
않습니다. “내 대화로 열기”는 확인된 현재 thread나 공유본 초안을 열며, 내가 맡기와 턴 전송은 별도 행동입니다.
대화의 신원이 모호하면 열 수 없는 상태로 둡니다.

실행 중인 이슈 worker는 `akra kernel issue ask_issue_decision`으로 선택형 질문을 직접 열 수 있습니다
(IA8-1, [#2566](https://github.com/RefinedStone/codex-exec-loop/issues/2566)). 명령은 worktree의 현재
branch, 질문, 2~32개의 선택지, 선택적 권고를 받습니다. 이슈 번호는 받지 않습니다. 서버가 그 branch의
실행 lease, thread, 작업 지시의 이슈를 찾습니다. 질문과 선택지 이름은 다른 결정과 같은 공유본 정책을
지나고, 선택지의 효과 문장은 고정입니다. 명령은 질문한 연결을 기록하고 `agent_question` 결정 카드를 열며,
그 lease generation의 task를 `awaiting_user`로 둡니다. worker는 이어서 턴을 끝냅니다. 기존 보존 경로가
thread와 worktree를 남기며, 그 대기에는 두 번째 awaiting_user 카드를 열지 않습니다. 같은 질문을 다시
보내면 같은 카드를 돌려줍니다. 이슈마다 열린 에이전트 질문은 하나입니다. 다른 질문은
`issue_question_limit`과 그 `next`로 거절합니다. 질문한 연결은 자기 질문에 답하지 못하며
(`own_issue_question`), 모든 답에는 검증된 사람 확인이 필요합니다. 답은 위의 재개 claim으로 같은 thread에
한 번 전달되며, 질문·고른 선택지·선택적 공유 설명으로 이루어집니다. 생성된 `akra-kernel` skill이 사용법을
설명합니다.

신뢰된 통합은 변경할 수 없는 작업 사실입니다. 실행 진행을 `done`으로 고정하고, 외부 이슈의 열림·닫힘은
따로 둡니다. 이후 `observe_again` 복구는 이 상태와 최초 통합 신원을 보존하면서 통합 후 검증을 다시
관찰합니다. 새 구현 task를 만들지 않으며, 통합 후 큐 복구는 차단합니다. 한도 소진으로 `failed`였던
이슈도 뒤늦게 신뢰된 통합이 확인되면 `done`으로 바뀔 수 있지만, 취소 상태와 보류 표시는 보존합니다.

현재 구현의 [외부 피드백(#2552)](../../reference/current-product.md#issue-automation-feedback),
[통합과 외부 이슈 닫힘(#2553)](../../reference/current-product.md#issue-integration-and-external-closure),
[Desktop 실행 추적(#2554)](#이슈-실행-추적-화면) 계약은 연결한 reference를 따릅니다.
결과 반환까지의 [흐름 검증(#2555)](#이슈-자동화-흐름-검증)은 아래에 구분해 기록합니다.

### Gated 자동 시작과 예산

IA5-1 ([#2556](https://github.com/RefinedStone/codex-exec-loop/issues/2556))은 명시적인 런타임
Gated 선택을 추가합니다. 최초 선택은 자동 시작에 동의하는 네이티브 확인이 필요합니다.
런타임 선택 없이 파일에만 `gated`나 `auto`를 적으면 유효 수준은 Propose 이하로 제한하며,
원본 파일은 바꾸지 않습니다. 런타임 Gated에도 사용자·저장소 상한(공개 저장소에 설정된 Propose 상한 포함),
작성자 신뢰, 보호 경로와 사람 필수 규칙을 적용합니다.

시작 가능한 Ready 이슈의 유효 수준이 Gated이고 해당 위험 등급의 Start 관문이 `auto`일 때만
자동으로 작업을 등록합니다. 사람 결정을 만들어 대신 승인하지 않고 정책 권한을 기록합니다.
Start가 `human`이면 현재 사람 결정이 필요하며, Gated의 전달과 통합에도 사람 리뷰를 유지합니다.

| 예산 | 적용 기준 |
| --- | --- |
| `max_running` (기본 2) | 작업 공간의 미종결 예약을 원자적으로 검사합니다. 큐 대기·실행 중·리뷰 중과 등록 전 시작 예약을 포함하며, 사람 시작과 정책 시작이 한도를 공유합니다. |
| `max_started_per_day` (기본 5) | UTC 날짜별 최초 시작 접수를 작업마다 한 번 셉니다. 재접속·응답 유실 복구·재시작은 같은 작업을 다시 차감하지 않습니다. |
| `max_attempts` (기본 3) | 이슈 작업의 구현 시도를 영속 실행 admission에서 제한하며, 보완 task도 포함합니다. |

저장소 설정은 사용자 한도를 낮출 수만 있습니다. 생략한 값은 내장 기본값을 유지하고, 0은 새 시작을
막습니다. 예산으로 접수가 막힌 미시작 이슈는 Ready와 `budget_exhausted` 이유를 유지합니다.
예산 대기는 별도 투영이므로 다른 이슈의 예산 사용이 기존 승인 fingerprint를 바꾸지 않습니다.

Gated 선택이나 이슈 Start는 전역 병렬 pool을 켜지 않습니다. pool이 꺼져 있어도 작업 등록은 가능하며,
병렬 실행을 명시적으로 켜기 전까지 `ExecutionDisabled`로 대기합니다. 실행 한도는 배분 허가보다 먼저
설치합니다.

이미 실행 중인 커널은 확인된 유효 자율 수준이 Gated/Auto이면 클라이언트가 모두 떠나도 유지합니다.
Observe/Propose의 수집만으로는 기존 idle 종료를 막지 않습니다. 커널 유지 판단은 실행 허가를 대신하지
않으며, 접수와 배분은 현재 정책을 다시 검증합니다. 프로세스 재시작 뒤 커널을 무인으로 기동하는 기능은
추가하지 않습니다. 다음 정상 연결 때 저장된 런타임 선택과 작업을 복구합니다.

### 바인딩별 Pause / Resume

[바인딩별 Pause / Resume](../../reference/issue-binding-pause.md)는 수집 설정과 선택한 자율
수준을 유지하면서 특정 바인딩의 새 자동 행동을 닫습니다. 요청 접수와 완료 영수증을 구분하며,
현재 정책에 결속된 Native 확인으로 재개합니다. 기존 실행 사실과 Human 답변·작업별 보류는
보존하고, 다른 바인딩과 일반 작업은 계속 진행합니다. 실행 중인 worker turn을 강제 종료했다는
의미는 아니며, client 없이 Gateway를 다시 시작하는 기능은 #2561 범위입니다.

### Telegram 결정 알림과 답

IA8-3 ([#2568](https://github.com/RefinedStone/codex-exec-loop/issues/2568))은 기존 `akra telegram`
runner 로 결정 요청, 중재자의 결정, 작업 실패를 알리고 `/decide <decision_id> <option>` 으로 답을
받습니다. 사용자 정책의 `feedback.telegram` 만 알림을 켭니다. 저장소 정책은 끌 수만 있습니다.
이 값은 정책 판에 들어가지 않으므로 켜도 열린 결정이 낡지 않습니다.

- 알림에는 식별자와 닫힌 enum 이름만 들어갑니다. 이슈의 제목, 본문, 질문 글, 경로, 오류 글은 넣지 않습니다.
- 알림 intent 는 저장소 authority store 에 bot stream 과 chat 마다 한 번 기록합니다. 재시작해도 다시 보내지 않습니다.
  전송 실패나 전송 중 종료는 `unknown` 으로 남고 다시 보내지 않습니다 (at-most-once).
- 답은 kernel 명령 `answer_issue_decision` 이고 `caller` 는 `akra-telegram` 입니다. Desktop 확인이 없으므로
  `by: agent` 로 기록되며 `human` 관문을 통과하지 못합니다 (Q-IA11). 판이 바뀐 요청의 답은 `superseded` 로 알립니다.

## 이슈 실행 추적 화면

IA4-4 ([#2554](https://github.com/RefinedStone/codex-exec-loop/issues/2554))는 기존 이슈 상세에
저장된 실행 상태와 서버의 복구 이유·다음 행동을 표시한다. 목록의 실행 중·리뷰 중·끝남 묶음은
서버 투영을 그대로 사용한다. 현재 대화, 이슈, 검증한 PR로 이동하는 기존 경로를 연결한다.

실행 횟수의 분모는 현재 유효 정책의 상한이며, 정책을 읽지 못하면 미확인으로 남긴다.
실행 차단이나 통합 뒤에 0으로 내려간 실행기 제한을 표시 예산으로 쓰지 않는다. 검증 횟수와
실제 피드백 게시 횟수는 따로 표시한다. 실행 기록이 없는 경우와 읽기 실패·다른 작업의 기록은
구분한다. 리뷰 PR 주소는 작업 지시·task·현재 활성 검증의 계보를 확인한 값만 보존한다.

통합 완료, 외부 이슈의 열림·닫힘·미확인, 게시 결과 확인 여부는 서로 다른 사실이다.
통합 완료와 외부 이슈 열림, 계약 복구 필요, 게시 결과 확인 필요를 동시에 표시할 수 있다.
복구 이유와 다음 행동은 서버 문구이며, 실행 가능한 개입은 기존 서버 actions를 따른다.
대화 열기는 현재 thread 대상을 다시 조회한다. “다시 확인”은 이슈 상세 query만 보내며,
수집·실행 재시작·피드백 재전송·모델 턴을 유발하지 않는다.

최근 기록은 같은 이슈의 전체 식별 좌표에 맞는 실제 이벤트 최대 20개이다. 영속 기록과 최근
runtime 기록을 sequence로 합치고 중복을 없애며, 기록 시각이 역전되어도 sequence 순서를
유지한다. 21번째 일치 기록으로 보존된 이전 기록의 존재를 알린다. 저장소를 읽지 못한 상태는
명시하고, 빠진 기록을 projection의 revision으로 만들어 내지 않는다. 범용 이력 페이지 기능은
포함하지 않는다. 실행·통합·닫힘·피드백 이벤트는 현재 이슈를 다시 조회하며, 다른 작업 공간이나
이전 연결·선택의 늦은 응답은 기존 경계에서 버린다.

## 이슈 자동화 흐름 검증

IA4-5 ([#2555](https://github.com/RefinedStone/codex-exec-loop/issues/2555))의 결합 회귀는 실제
collection·decision·coordinator·feedback·execution 서비스, 파일 기반 SQLite, slot worktree와
로컬 bare Git remote를 연결한다. source/provider 응답, worker 완료와 검증된 사람 확인 capability는
fixture가 제공한다. 초기 Linux 실행에서 결합 회귀 7개가 모두 통과했으며 실제 모델 확인은 미실행이다.

현재 publication은 Unix/Windows별 실제 lease를 사용하며 Windows는 private SQLite 일지에
저장한다. non-Unix PrivateRuntimeLease의 미지원 fallback을 Windows 게시 전체로 설명하지 않는다.
결합 suite는 Unix와 Windows에서 컴파일하고, 현재 9개 시나리오를 Windows native gate 두 곳에
등록한다. Windows fixture는 실제 owner-private ACL을 설정·검증하며 planning 초기화에도 실제
SQLite authority API를 사용한다. 미지원 direct filesystem fixture로 대체하지 않는다.
[검증 기록](../../validation/issue-automation-propose-flow.md)에서 원래 Linux 실행과 현재 Windows
native 결과, 아직 실행하지 않은 실제 모델·외부 GitHub 흐름을 구분한다.

등록 전 실패와 등록 commit 뒤 ACK 유실, 댓글 효과 뒤 ACK 유실·첫 readback 실패를 주입하고
같은 영속 경로에 서비스를 새로 조립한다. task 신원 보존, 합성 이벤트 10,001개 추가 후 실제
retention과 durable receipt, 댓글 재전송 없는 읽기 확정을 검사한다. 대기 중 이슈 변경·보류와
source push 직전 takeover가 실제 실행·전달 경계에 도달하는지도 포함한다. 이 과정에서 등록 ACK가
유실된 뒤 실행 관찰이 task 연결만 복구하고 `Submitted`를 누락하던 버그를 수정했다. 최초 복구의
등록 fact와 계보를 같은 transaction에 저장하며 기존 계보에는 소급 생성하지 않는다.
서비스 재조립은 OS process kill 시험이 아니며 합성 이벤트는 모델 턴을 시작하지 않는다.

실제·가짜 경계, 테스트 필터와 실행 결과 기록란은 [검증 문서](../../validation/issue-automation-propose-flow.md)에
둔다. 실제 모델 호출과 시험용 GitHub 쓰기는 수행하지 않았다. live는 Linux에서 Desktop·Gateway·
확인 helper가 같은 사용자·`AKRA_HOME`을 공유하고, 사용자가 실제 native 확인 창에 응답할 수 있는
GUI를 사용하는 구성으로 계획한다. WSLg GUI와 GitHub·모델 인증은 아직 확인하지 않았다.
별도 사용자 허가와 제품의 native 시작 확인이 필요하며, 현재 구현 worker와 planning worker를
포함하는 경로에는 모델 턴 총 1회를 보장하는 전역 제한이 없다.

## Parallel 계약

- 인자 없는 `:parallel`/`:pa`가 enable-or-refresh 진입점이며 `:parallel on`은 없습니다.
- 처음 off에서 on으로 들어갈 때 readiness 확인, 보호된 3-slot pool reconcile, automation epoch
  생성, idle capacity만큼의 승인된 ready work dispatch를 수행합니다.
- 이미 활성화된 상태에서 다시 실행하면 readiness와 projection만 갱신합니다. Pool reset이나 두 번째
  epoch 생성은 하지 않습니다.
- `:parallel off`는 로컬 자동화를 중지하고 늦게 도착한 dispatch 결과를 무효화하지만 worktree는
  보호된 복구를 위해 남깁니다. Board를 닫는 것만으로 parallel mode가 꺼지지는 않습니다.
- Pool, lease, task, session, distributor mutation은 application과 durable cross-process gate를
  통과합니다. TUI state는 capacity, retry, dispatch 정책을 결정하지 않습니다.
- Worker는 활성 app-server 실행 profile을 상속합니다. 기본값은 approval prompt가 없는 unattended
  `danger-full-access`이고 변경을 commit하지 않습니다. 제한 profile에서 발생한 approval 요청은
  unattended connection이 계속 거부합니다.
  Host가 정확한 lease, worktree, branch, 고정 base, 변경 파일 제한, 최종 clean 상태를 확인한 뒤
  source commit을 만듭니다.
- 전달은 source push, PR 자동화/검토 확인, 정확히 검토된 범위의 integration branch 통합, remote
  확인, identity-checked cleanup 순서로 직렬 실행됩니다.
- Remote, repository, visibility, integration branch, base OID, source SHA, reviewed range는 전달
  전에 고정합니다. Drift가 생기면 mutable checkout 상태로 fallback하지 않고 차단합니다.
- 기본은 사람 review 필수입니다. Public repository 또는 autonomous delivery는 parent process의
  정확한 opt-in이 필요하며 repository config로 권한을 부여할 수 없습니다.

Board는 readiness, pool slot, active roster, 선택한 lifecycle, distributor head, queue 상태,
dispatch 보류 사유를 읽기 전용으로 보여줍니다.
Focused board도 같은 alternate-screen fullscreen frame transaction을 사용합니다. Parallel event는
앱이 소유하는 하나의 stream model로 렌더링하며 host history insertion이나 durable/live 분할을
사용하지 않습니다. 높이가 부족하면 title만 숨기고 event 순서와 row는 유지합니다.
`:peek`은 활성 agent 대화를 읽기 전용으로 미리 보여줍니다. Agent나 overlay를 바꾸면 늦게 도착한
결과가 최신 preview 또는 interactive conversation을 교체하지 못합니다.

## Admin 게임 프런트엔드

로컬 Admin 그래픽 dashboard는 같은 planning·parallel fact를 수동적으로 보여 주지만, harness
control은 실제 application command입니다. CSRF로 보호된 browser action은 하나의 persistent
`ParallelModeControlPlaneHandle`을 통해 automation epoch 활성화, 다음 accepted task 요청,
supervisor refresh, loop 비활성화를 수행합니다. HTTP adapter가 Git, GitHub, pool, distributor
adapter를 직접 호출하지 않습니다.

Post-merge PR 검증은 Admin/TUI refresh loop가 아니라 영속 application scheduler입니다. 저장소 로컬
`akra.prValidationMode`가 없으면 `observe`가 기본이므로 provider evidence와 정확한 Actions target
SHA는 기록하지만 자동 Queue admission은 차단합니다. `remediate`는 typed actionable finding만 기존
Planning Queue와 일반 worker lease/worktree 수명주기로 admission하고, `off`는 history를 삭제하지
않고 새 polling만 중지합니다. Admin Validation Rail은 Integrated, Verifying,
RemediationQueued, RemediationRunning, Verified, Blocked, Failed를 구분하고 rollout banner에서 실제
mode, Queue admission, Ruleset 별도 승인 경계를 표시합니다. 자세한 운영 절차는
[PR 검증 운영 전환 runbook](pr-validation-rollout.md)에 있습니다.

Rollout timing evidence는 별도 read path를 사용합니다. Application query service가 collector schema,
repository/base identity, generated time, evidence SHA, 48시간 freshness 경계를 검증한 뒤 actual과
historical Fast Gate 분포, CI/Post-Merge timing, 표본 범위, quota, typed warning을 projection합니다.
Repository authority는 redacted snapshot 최대 64개와 정확한 collection lease/CAS 상태를 보관합니다.
Dashboard bootstrap에는 최신 summary만 들어가고 evidence drawer가 cursor로 안정 정렬된 history를
최대 20개까지 lazy load합니다. SSE는 evidence revision invalidation만 전달합니다. Durable replay는
freshness를 다시 계산하며 source/store 장애가 발생해도 마지막 유효 read-only projection으로
degrade하고 parallel control plane은 중단하지 않습니다.

`/admin/akra`의 PixiJS 8 world는 같은 dashboard snapshot을 사용합니다. 검증된 frontend store,
semantic camera zoom, worker 이동, 가구 occlusion, scene selection은 presentation에만 속합니다.
상세 계약은 [Admin 게임 프런트엔드](admin-game-frontend.md)에 있습니다.

`akra admin --debug-harness`는 같은 dashboard 계약 뒤에서 application이 소유하는 비영속 Fake
scenario clock을 시작합니다. Normal delivery, blocked recovery, queue pressure를 실제 planning,
parallel, Git, GitHub 권위를 바꾸지 않고 재생하며 PR 검증 복구 시나리오 열 개도 제공합니다.

## Gateway 데몬

`akra-gateway` 는 로컬 클라이언트(Akra Desktop, kernel CLI)를 Gateway 가 소유한 `codex app-server` 에
중계하는 상주 데몬이다. [Akra Desktop 계획](../../plan/17-akra-desktop/README.md)의 P1 이다. Akra Desktop
(`desktop/`)은 소스에서 실행하는 개발판이며 설치 패키지는 아직 없다.

- 접속 주소: unix 는 `$AKRA_HOME/run/gateway.sock` (디렉터리 `0700`, 소켓 `0600`). Windows 는 named pipe
  `\\.\pipe\akra-gateway-<사용자 SID>-<authority profile ID>` 이고, 사용자 전용 보안 설명자,
  첫 인스턴스 생성, 원격 거부를 쓴다. suffix는 기본 프로필을 포함해 기존 provider authority의 64자리 ID이다.
  서로 다른 홈은 다른 pipe를 쓰며, 이미 존재하는 경로의 대소문자 별칭과 허용되는 조상 junction 경유 경로는
  같은 ID를 유지한다. credential 이름과 프로필 경로 검증은 그대로이다. TCP 포트는 열지 않는다.
  시작하면 `akra-gateway listening on <주소>` 를 출력한다.
- `akra-gateway --print-endpoint` 는 접속 주소 한 줄을 출력하고 끝난다. 추가 인자를 허용하지 않으며,
  진단·녹화·디렉터리·잠금·키 저장소·upstream·listener 초기화 전에 프로필만 읽는다.
- Windows Desktop은 선택한 Gateway 실행 파일에 이 주소를 묻고, 같은 실행 파일·환경·작업 디렉터리를
  일반 접속·위임 대화·확인 창·daemon 시작에 사용한다. helper 실패·시간 초과·구버전 응답·잘못된 출력은
  접속 전에 차단한다. Browser·Vault 등 다른 native helper도 선택한 같은 절대 경로의 실행 파일을 재사용하며,
  작업공간을 다루는 helper의 cwd는 그 작업공간을 유지한다. Unix 소켓 해석과 Desktop의 명시적인
  `AKRA_GATEWAY_ENDPOINT` override는 기존 계약을 유지한다.
- Windows Desktop과 Gateway는 함께 업데이트한다. 진행 중 작업을 마친 뒤, 터미널에서 시작한 구버전
  Gateway는 그 터미널에서 Ctrl+C로 종료한다. 백그라운드 프로세스는 Windows 작업 관리자에서 실행 경로와
  PID로 해당 `akra-gateway.exe` 를 식별해 종료한다. Desktop 창만 닫으면 daemon이 남을 수 있다.
  그 뒤 원하는 `AKRA_HOME` 으로 업데이트한 Desktop을 시작한다. 같은 프로필 잠금을 쥔 구버전 daemon은
  먼저 종료되어야 한다. 클라이언트가 기존 SID-only pipe로 fallback하거나 실행 중인 Gateway를 자동 종료하지 않는다.
- upstream: `codex app-server --listen unix://$AKRA_HOME/run/codex-app-server.sock` 를 TUI 와 같은 고정
  실행 파일, `-c` 보안 설정, 정리된 환경으로 실행한다. 종료되면 1초~30초 간격으로 다시 시작하고, 그 횟수를
  `akra/gateway/info` 로 알린다.
  upstream pid 는 `$AKRA_HOME/run/gateway-upstream.pid` 에 적는다. unix 에서 새 Gateway 는 비정상 종료한 Gateway
  가 남긴 upstream 을 끝낸 뒤 자기 upstream 을 시작한다 (그 프로세스가 아직 같은 소켓의 `app-server` 일 때만).
- 세션: 클라이언트 WebSocket 마다 `codex app-server proxy --sock …` 자식 프로세스를 하나씩 연다. 그래서
  `initialize`, 요청 ID, 스레드 구독은 접속마다 따로이다. 프레임은 바꾸지 않고 전달하고 `akra/*` 요청만
  Gateway 가 답한다 (`akra/gateway/info`: Gateway·codex 버전, 시작 시각, upstream 재시작 횟수). upstream 이
  다시 시작되면 close `1012`, upstream 을 쓸 수 없으면 close `1013` 으로 클라이언트를 닫는다.
- 호스트 (plan 25 S1a): 접속은 WebSocket 요청 경로 `/host/<id>` 로 upstream 호스트를 고른다. 다른 경로는
  `local` 이다. 운영 구성은 `local`(위의 app-server) 하나만 등록한다. 모르는 id 는 close `1008` 로 닫는다.
  `akra/gateway/info` 는 `host`(이 접속의 호스트)와 `hosts`(호스트마다 id, codex 버전, 시작 시각, 재시작
  횟수)도 돌려준다. `local` 이 아닌 접속에서 `akra/kernel/*` 는 `-32601` 로 거절하고, `akra/context/*` 는 빈
  `resources` 로 답하며 장부를 읽거나 쓰지 않는다. `akra/mcp/*` 는 그대로이고 `AKRA_GATEWAY_RECORD` 는
  기록하지 않는다.
- Desktop 의 원격 호스트 (plan 25, S2 의 Desktop 부분): Desktop 은 `akra/gateway/info` 의 `hosts` 를 읽는다.
  `local` 이 아닌 호스트가 있으면 명령 팔레트에 "클라우드 에이전트 켜기 / 끄기" 가 보인다. 기본값은 꺼짐이고,
  켤 때 경고를 먼저 보인다. 켜져 있는 동안 창마다 원격 호스트 하나에 Gateway 접속 하나를 `/host/<id>` 로 더
  열고, 사이드바에 그 호스트의 구역과 스레드를 보인다. 원격 스레드는 읽기 전용으로 열린다: Desktop 은 원격
  호스트에 턴, 새 스레드, 승인 응답을 보내지 않고, 원격 대화는 커널, 변경, 문서, 터미널 패널을 쓰지 않는다.
  원격 상태는 메모리에만 있다. Gateway 가 `1008` 로 닫은 접속은 다시 시도하지 않는다. 운영 구성은 `local` 만
  등록하므로 운영에서는 이 명령과 구역이 보이지 않는다. 원격 upstream adapter 는 아직 없다
  (`desktop/src/main/gatewayConnection.ts`, `desktop/src/renderer/session/`).
- 커널 프로토콜(`akra/kernel/*`, plan 18 K3 프로토콜 v0): 클라이언트가 작업 공간과 함께
  `akra/kernel/attach` 를 보내면 그 공간이 속한 저장소의 커널에 붙는다. Gateway 는 처음 붙을 때 커널을 만들고,
  남은 일이나 확인된 Gated/Auto 자동화가 있으면 클라이언트가 모두 떠나도 유지한다. 그래서 자동 후속과 병렬
  배분을 계속할 수 있다. 한 저장소의 worktree 들은 커널
  하나를 함께 쓰고, 커널은 대표 checkout 에서 일한다. Akra 병렬 slot worktree 에서 붙거나 대표 checkout 이 없는 저장소(bare 저장소)에 붙으면 실패한다. 다른
  프로세스(TUI)가 그 저장소의 커널을 돌리면 attach 는 `-32012` 로 실패한다. 붙은 뒤에는 `akra/kernel/command`,
  `akra/kernel/query` 를 보내고 `akra/kernel/event` 알림을 받는다. 붙기 전 요청은 `-32011` 로, 커널이 시간 안에
  답하지 않으면 `-32013` 으로 실패한다(명령은 그 뒤에 처리될 수 있다). `akra/kernel/detach` 답 뒤에는 이벤트가
  오지 않는다. `akra/kernel/describe` 는 메서드, 명령, 조회, 이벤트 목록을 준다. 조회와 이벤트 `planning`, `parallel` 은
  planning 큐와 병렬 작업 상태(pool, 에이전트, 병합 큐, PR 검증)를 준다. `refresh_planning` 은 큐를 다시 읽는다.
  조회 `history`(`{"type": "history", "after": <cursor>, "limit": <n>}`)는 커널의 판단 사건 기록을 기록 순서대로
  나누어 읽고 `records` 와 `next_after` 로 답한다. 다음 조회에는 `next_after` 를 `after` 로 보낸다. 새 기록은 같은
  `sequence` 로 `recorded` 이벤트로도 바로 온다. `resync` 뒤에는 마지막으로 본 sequence 뒤를 `history` 로 읽는다.
  클라이언트가 붙어 있는 동안 커널은 병렬 감독 스냅샷을 새로 고친다. 첫 붙기 때 pool 을 바꾸지 않는 감독 점검을
  한 번 한다(TUI 병렬 화면처럼 push 준비 점검을 한다).
- 붙은 클라이언트도 남은 일(턴, 승인, 자동 후속, 평가, planning 작업, 켜진 병렬 모드, 도는 병렬 작업,
  확인된 유효 Gated/Auto 자동화)도 없이
  10분이 지난 커널은 내려간다. 그러면 TUI 가 그 저장소 잠금을 잡을 수 있다. 다음 붙기가 커널을 다시 시작한다.
  Gateway 가 끝날 때는 upstream app-server 보다 커널을 먼저 멈춘다.
- 커널은 자기 `codex app-server proxy` 연결로 Gateway upstream app-server 를 함께 쓴다. 그래서 클라이언트는
  커널이 돌리는 thread 를 `thread/resume` 해서 그 턴 알림을 실시간으로 받는다.
- 사용자당 Gateway 는 하나이다. 두 번째 인스턴스는 `another akra-gateway is already running` 으로 끝난다.
  자식 프로세스는 Gateway 와 함께 끝난다 (Windows 는 job object).
- `AKRA_GATEWAY_RECORD=1` 이면 세션마다 텍스트 프레임을 사용자 전용 `$AKRA_HOME/recordings/` 에 JSONL 로
  남긴다. 녹화 파일은 실제 대화를 담으므로 커밋하지 않는다.
- TUI, Admin, Telegram 경로는 자체 stdio app-server 를 그대로 쓴다 (계획 P-08).

## 복구와 제한

- 잘못되거나 충돌한 planning update는 continuation을 멈추고 검토 근거를 보존합니다.
- Store-backed claim으로 재시작 후 공식 refresh와 distributor 복구가 가능하지만 operator 소유
  integration history를 hard reset하지 않습니다.
- Non-Git workspace는 planning authority를 사용하지만 Git worktree pool은 사용하지 않습니다.
- Akra TUI 는 저장소(linked worktree 포함)마다 하나만 돕니다. TUI 는 화면을 열기 전에 저장소 커널 잠금
  `$AKRA_HOME/projects/<namespace>/runtime/kernel.lock` 을 잡습니다. 두 번째 TUI 는 쥔 pid 와 함께
  `another Akra kernel already runs for repository …` 를 보이고 끝납니다. 잠금 파일을 아예 열지 못하면 경고를 남기고
  잠금 없이 시작합니다.
- Planning 상세 작성은 수동이며 `llm-assisted` editor 경로는 비활성화되어 있습니다.
- Primitive-sensitive TUI 변경과 관련 restart/distributor/multi-worktree 흐름은 실제 terminal
  evidence가 필요합니다.

## 코드 진입점

- Core: `src/core/`
- TUI: `src/adapter/inbound/tui/`
- CLI: `src/adapter/inbound/cli.rs`
- Admin: `src/adapter/inbound/admin_api/`
- Telegram: `src/adapter/inbound/telegram_bot/`
- Gateway: `src/adapter/inbound/gateway/`, `src/adapter/outbound/app_server/gateway_upstream.rs`
- Desktop (개발 중, 계획 P2): `desktop/` — 창마다 `akra-gateway` 에 접속하는 Electron 앱. `desktop/AGENTS.md` 참고.
  "Akra" 옆 패널은 열려 있는 동안만 열린 스레드 폴더의 저장소 커널에 붙고, 일이 남은 대화, 자동 후속, 병렬 작업,
  planning 큐를 보인다 (`desktop/src/renderer/kernel/`)
- Planning: `src/application/service/planning/`, `src/domain/planning/`
- Parallel: `src/application/service/parallel_mode/`, `src/domain/parallel_mode/`
- App-server adapter: `src/adapter/outbound/app_server/`
- SQLite authority: `src/adapter/outbound/db/sqlite_planning_authority_adapter.rs`
