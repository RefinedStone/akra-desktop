# 호스트가 실행한 Task 검증

관련: [Task 완료 기준](task-acceptance.md), [작업자 증거 기록](task-evidence.md),
[자동 실행 선행 조건 #2560](https://github.com/RefinedStone/codex-exec-loop/issues/2560).

## 검증 범위

사용자가 `command` 완료 기준에 `verification_recipe: "git_diff_check_v1"`을 선택하면,
실행 중인 task에 대해 호스트의 고정 검증을 요청할 수 있다. 기준을 저장하는 것만으로 검증을
시작하지 않는다. 기존 기준의 recipe 생략 또는 `null`은 검증 미설정이며 이전 JSON과 기준 hash를
유지한다. `data`, `http`, `screen` 기준에 이 recipe를 설정하는 요청은 거절한다.

빌드나 테스트를 호스트에서 실행하려면 `repo_declared_command_v1`을 선택한다(아래 참조).

`GitDiffCheckV1`은 호스트가 정한 delivery base tree와 관찰한 source tree 사이에서 Git의
`diff --check`를 실행한다. 성공은 해당 범위의 새 공백 오류와 충돌 표식 검사 결과다. 빌드,
단위·기능 테스트 또는 scenario 전체의 성공을 의미하지 않는다. 차이가 없는 두 tree도 성공할
수 있다. 이 실행은 모델을 호출하지 않는다.

검사 대상은 이 recipe가 해석할 수 있는 UTF-8 텍스트 변경이다. NUL이나 비 UTF-8 bytes를 포함한 blob, symlink,
gitlink, 불완전한 Git 출력, 변경 경로 4,096개 초과, 개별 blob 8 MiB 또는 읽을 blob 합계
64 MiB 초과는 실행 가능한 검증 대상으로 인정하지 않는다. 합계는 중복을 제외한 이전·새 blob
전체를 센다. 실행 파일·설정·입력을 안전하게
고정할 수 없는 경우에도 성공을 만들지 않는다.

## 요청과 결과 조회

### 저장소 선언 문자열 검사 (`repo_git_grep_v1`)

`command` 기준의 두 번째 선택지는 고정 소스의 `.akra/verify-grep.json`을 읽는다.
예: `{"path":"README.md","literal":"Installation"}`. 필드는 정확히 두 개다.
`path`는 소스 tree의 일반 파일(최대 8 MiB)이며 각 경로 요소는 영문·숫자·점·밑줄·하이픈만
허용한다. `literal`은 줄바꿈 없는 인쇄 가능한 ASCII 문자열(최대 256바이트)이다.
호스트가 고정한 Git으로 `grep --quiet --no-textconv --fixed-strings -e <literal> <tree> -- <path>`를
실행한다. 종료 코드 0은 해당 파일에서 지정 문자열을 찾았음을 뜻한다. 저장소 스크립트, 셸,
빌드 도구, 외부 실행 파일은 선택할 수 없다.

사용자가 호스트 확인 창에서 실제 argv, 비어 있는 private 작업 경로, 실행 파일 및 환경 hash,
고정 소스·기준 tree를 확인한 한 번의 실행만 허용한다. 작업 중인 파일이 바뀌어도
이미 준비한 명령이나 입력을 바꾸지 않는다. 취소·시간 초과·확인 창 부재는 통과가 아니다.
기존 30초 제한에는 확인 대기 시간도 포함된다. stdout·stderr의 각 1 MiB 상한은 동일하다.
자동 완료는 이 검사를 시작하지 않으며 `enforce`는 수동 실행의 현재 receipt 또는 면제를 요구한다.
일반 조회, 명령 요청 및 공개 이벤트는 선언 문자열이나 실제 argv를 전달하지 않는다.

### 저장소 선언 스냅샷 테스트 (`repo_snapshot_test_v1`)

결과 파일을 저장소에 기록하는 테스트는 같은 소스 tree에 있는 기대 파일과 결과 파일을 비교할 수 있다.
예를 들어 `.akra/verify-snapshot.json`에 `{"actual":"out/result.txt","expected":"fixtures/result.txt"}`를 기록한다.
두 경로는 서로 다른 일반 파일이어야 한다. 경로 문자 및 파일별 8 MiB 제한은 문자열 검사와 같다.
호스트 확인 창에서 고정 tree와 두 경로를 확인하면 Git이 두 blob을 비교한다.
내용이 같으면 종료 코드 0, 다르면 1이다. 실행 시 결과 파일을 새로 생성하지 않는다.
이 테스트도 수동 승인, 공통 30초 deadline, stream별 1 MiB 제한 및 receipt 갱신 규칙을 따른다.

### 저장소 선언 명령 실행 (`repo_declared_command_v1`)

저장소의 테스트나 빌드 명령 하나를 고정 소스에서 실행한다. 고정 소스의
`.akra/verify-command.json`에 다음처럼 선언한다.

```json
{"program":"cargo","args":["test","--offline"]}
```

필드는 정확히 두 개다. 다른 필드(`env`, `cwd` 등)가 있으면 실행하지 않는다.

- `program`은 경로가 아닌 이름이다. 영문·숫자·점·밑줄·하이픈으로 최대 64바이트이며 점으로
  시작할 수 없다.
- 호스트는 자신의 `PATH`에서 이 이름을 찾는다. 기존 신뢰 실행 파일 검사를 통과한 native 실행
  파일만 허용한다. 저장소 안의 파일, 셸 스크립트, `.cmd`·`.bat`, 다른 사용자가 쓸 수 있는
  파일은 거절한다. Windows에서 `npm`처럼 `.cmd`로만 설치된 도구는 사용할 수 없다.
- `args`는 최대 32개다. 각 인수는 1~256바이트의 인쇄 가능한 ASCII 문자열이다. 셸을 거치지
  않고 인수 그대로 전달한다.

호출자는 명령, 인수, 환경, 경로를 정할 수 없다. 선언은 고정 source tree에서만 읽는다.

**준비.** 호스트는 고정한 Git으로 source tree를 private 디렉터리에 복사한다. 일반 파일만
복사한다. symlink, submodule(gitlink), `.git` 경로 요소가 있거나, 파일 16,384개 또는
합계 256 MiB를 넘으면 실행하지 않는다. 작업자의 작업 tree는 사용하지 않는다. 기존 변경 입력
검사(경로 4,096개, blob 8 MiB, 합계 64 MiB)도 그대로 적용한다.

**환경.** 기존 고정 환경을 사용한다. `HOME`·`USERPROFILE`·`XDG_CONFIG_HOME`은 private
home, `TMP`·`TEMP`·`TMPDIR`은 private temp이다. `PATH`는 실행 파일이 있는 디렉터리 하나다.
작업 경로는 private 복사본이다. 사용자 환경 변수는 전달하지 않는다.

**승인.** 매 실행마다 호스트 확인 창이 실제 argv, 작업 경로, 실행 파일 hash, 환경 hash,
고정 소스·기준 tree를 보여 준다. 확인 창은 이 프로그램이 샌드박스 없이 현재 OS 사용자로
실행되며 파일을 읽고 네트워크를 쓸 수 있다고 알린다. 승인하지 않으면 실행하지 않는다.
자동 완료와 Auto 전달은 이 recipe를 실행하지 않는다.

**시간과 출력.** 준비와 확인 대기에는 기존 30초 deadline을 적용한다. 프로그램 실행에는
승인 뒤에 새 10분 deadline을 적용한다. stdout·stderr의 각 1 MiB 상한은 같다. 시간 초과는
`timed_out`, 출력 초과는 `output_limit`이며 통과가 아니다. 자식 프로세스는 기존 관리
프로세스의 정리 경로로 함께 종료한다.

**receipt.** manifest의 `program_name`에 선언된 이름을, `program_sha256`에 실행 파일 hash를
담는다. 두 필드는 이 recipe에만 있으며 다른 recipe의 manifest에 있으면 거절한다. `git_binary_sha256`은 계속 소스를 준비한 Git의
hash이다. `command_sha256`은 Git·실행 파일 경로와 hash, 인수, 환경 배치와 실행 제한을
묶는다. 기존 receipt는 이 필드가 없으므로 JSON과 hash가 바뀌지 않는다. source가 바뀌면 기존
receipt는 `stale`이다. 환경 hash에는 해석된 실행 파일 경로와 hash가 들어간다. 조회와 전달
게이트는 `program_name`을 호스트 `PATH`에서 다시 찾아 hash를 계산한다. 실행 파일이 바뀌면
`stale`, 찾을 수 없거나 신뢰 검사에 실패하면 `unavailable`이다.

**격리 수준.** 이 recipe는 보안 경계가 아니다. 프로그램은 현재 OS 사용자 권한으로 실행되며
private 복사본 밖의 파일을 읽고 쓸 수 있고 네트워크를 사용할 수 있다. 사용자 검증기의 제한
프로필(#2703)을 재사용하지 않는다. 실행 전 사람의 승인이 유일한 통제이다.

`request_task_verification`은 `planning` 범위의 **Runtime 명령**이다. 현재 커널이 없는
command-only 경로에서는 `kernel_unreachable`로 거절하며 예약을 생성하지 않는다.
입력은 다음 다섯 필드뿐이다.

| 필드 | 값의 출처 |
| --- | --- |
| `request_id` | 호출자가 재시도 동안 유지하는 요청 식별자 |
| `task_id` | 현재 task ID |
| `criterion_id` | 해당 task의 완료 기준 ID |
| `scope_id` | `task_evidence` 조회의 현재 64자리 scope 식별자 |
| `expected_acceptance_revision` | 같은 조회에서 읽은 기준 revision |

호스트는 현재 기준, recipe, 유일한 Running lease와 실행 권한에 예약을 결속한다. workspace는
기존 커널 context에서 정하며 명령 입력이 아니다. 호출자는 recipe, 명령·인수, 환경, 경로,
Git tree, 결과 status나 출력 hash를 지정하지 않는다. 진단용 caller 문자열도 실행 권한을
대신하지 않는다.

명령 결과 `task_verification_requested`는 `attempt_id`와 `changed`만 반환한다. 이 결과는
예약 사실이며 검증 성공이 아니다. 같은 `request_id`와 같은 좌표의 재전송은 원래 예약을
반환한다. 명령 자체의 `--idempotency-key`도 재시도 동안 유지한다.

tree snapshot, runner 준비와 실제 Git 프로세스는 호스트 worker에서 수행한다. 커널의 요청
경로에는 기존 저장소 권한 조회와 예약 transaction이 남는다. 이 권한 조회는 저장소 연결을
재검증하는 동기 Git metadata 조회를 포함할 수 있으므로 모든 I/O가 비동기라는 보장은 하지
않는다. 작업 중 커널은 살아 있고, 완료 사실의 저장 재시도나 outbox ACK 재시도도
실제 Git 프로세스를 다시 실행하지 않는다.

현재 상태는 다음 조회로 읽는다.

```sh
akra kernel query task_evidence --limit 64 --json
akra kernel query planning --json
akra kernel history --wait --json
```

`planning.task_evidence`는 첫 페이지만 포함한다. 전체 목록은 `task_evidence` 응답의
`next_task_id`로 이어 읽고, `planning_revision`과 `evidence_revision`을 함께 확인한다.
완료 사실은 `task_verification_finished` 이벤트로도 전달된다. 이벤트는 과거 실행 사실이므로
수신 자체로 현재 `passed`를 합성하지 않고 현재 조회를 사용한다.

## 작업자 보고와 호스트 실행의 구분

기존 기준의 `state`와 `evidence`는 작업자가 보고한 `pass`·`fail`·`blocked` 및 Human 면제를
그대로 담는다. 호스트 실행은 별도의 선택적 `host_verification`에 담는다. 두 결과는 서로
덮어쓰지 않으며 작업자의 `pass`나 비어 있지 않은 파일만으로 호스트 성공을 만들지 않는다.

| `host_verification.state` | 의미 |
| --- | --- |
| `pending` | recipe가 설정되었지만 실행 사실이 없거나 예약 후 준비 중 |
| `running` | 해당 예약의 고정 실행 준비가 저장됨; 아직 완료 사실 없음 |
| `passed` | 현재 기준·소스·검증 환경에 맞고, 완전한 capture와 exit code 0이 확인됨 |
| `failed` | 현재 기준·소스·검증 환경에 맞는 실행 사실이 성공 조건을 충족하지 못함 |
| `not_run` | 실행하지 못한 이유 또는 재시작으로 중단된 사실이 있음 |
| `stale` | 과거 예약·실행 사실은 있으나 현재 기준·소스·실행 권한과 맞지 않음 |
| `unavailable` | 현재 소스, 검증 환경 또는 sealed capture를 확실히 확인할 수 없음 |

`phase`는 저장된 예약의 `pending`, `running`, `finished` 단계이고 `state`는 현재 조회의
판정이다. recipe가 있지만 예약이 없으면 attempt와 receipt 없이 `pending`을 반환한다.
과거 receipt의 scope·source·결과는 현재 기준으로 다시 쓰지 않는다. dirty 작업 tree가 이후
호스트 commit과 같은 tree가 되었다면 HEAD 변경만으로 무효화하지 않는다. 파일이나 환경을
확인할 수 없으면 과거 exit code 0을 현재 성공으로 승격하지 않는다.

공개 receipt에는 원래 기준 scope, attempt 번호, recipe, base/source 식별자, 실행 파일·명령·환경·
설정 fingerprint, 종료 종류, 시각·경과 시간과 stream/capture hash·크기만 담는다. `exited`,
`timed_out`, `cancelled`, `output_limit`, `signalled`, `io_failure`를 구분하고, 시작 전 거절은
`not_run`, 재시작 복구는 `interrupted`로 보존한다. 실제 실행 뒤 capture 저장에 실패해도 실행
사실은 남을 수 있지만 현재 `passed`로 인정하지 않는다. UTC 시각은 역행할 수 있으므로
`duration_ms`는 별도의 monotonic 관측값이다.

## 실행·출력 보존 경계

runner 준비 중의 Git 명령과 최종 recipe 실행은 공통 30초 deadline을 사용하고, stdout과 stderr는
각각 1 MiB로 제한한다. 실행 파일 hash, 파일 I/O, 사전 source snapshot과 프로세스 정리까지
포함한 전체 요청이 30초 안에 종료된다는 보장은 아니다. 취소나 출력 한도에 도달하면 기존
관리 프로세스의 정리 경로로 종료한다. 출력이 일부만 수집되었으면 그 사실을
stream의 `complete`에 남기며 완전한 성공으로 판정하지 않는다.

호스트 capture는 private runtime의 다음 영역에 새 파일로 게시한다.

```text
evidence/sealed/verification/<attempt_id>/artifact
```

작업자의 incoming 파일을 읽어 호스트 실행 결과로 사용하지 않는다. 최대 8 MiB의 capture를
기존 private 권한·일반 파일·고정 부모 검사와 no-replace 게시 규칙으로 보존한다. 조회와 공개
이벤트에는 이 경로, stdout/stderr 원문, 실행 인수, session/lease·owner/run token을 노출하지
않는다. 같은 OS 사용자의 모든 프로세스를 격리하는 보안 경계라는 뜻은 아니다.

완료 receipt와 outbox 이벤트는 같은 transaction에 저장한다. 커널은 durable event ID와 정확한
payload를 비교해 append 후 ACK한다. ACK 유실과 history retention 뒤 재전달에서도 같은 사실을
다시 게시하지 않는다. 같은 event ID에 다른 결과가 오면 기존 기록을 덮어쓰거나 ACK하지 않는다.

같은 완료의 재처리나 재시작에 따른 자동 재실행은 없다. 재시작 때 미완료 예약은 `interrupted`로 마무리하고 새 프로세스를 시작하지
않는다. 사용자가 다시 검증하려면 현재 scope를 읽고 새로운 요청을 보낸다. 실패·중단된 예약도
기존 증거 저장소의 한도와 보존 규칙을 따른다.

## 병렬 완료의 자동 검증

live repository kernel의 병렬 완료는 명시적인 recipe가 있는 필수 `command` 기준을
호스트 commit 뒤, 공식 planning refresh 전에 검증한다. 병렬 dispatcher와 post-turn은
같은 live 검증 owner를 사용한다. 해당 기준이 없거나 현재 scope의 Human 면제로 충족되면
새 검증 프로세스를 실행하지 않는다. 일반 대화의 완료에는 이 경로를 추가하지 않는다.

자동 요청은 완료 turn·기준 scope·criterion·lease 세대·고정 전달 대상·호스트 source에
결속한 안정적인 ID를 사용한다. 시작 때 캡처한 `Leased` 상태가 같은 세대의 `Running`으로
진행한 것은 인정하지만 교체된 lease는 채택하지 않는다. 실제 runner도 기대한 clean commit과
tree, 실행 취소 상태를 확인한다. 저장소당 한 실행을 유지하고 다른 실행은 그 완료를 기다린다.

완료 worker는 Native host loop가 terminal receipt를 DB에 확정할 때까지 기다린다.
프로세스 응답, 채널 완료 또는 아직 실패 중인 finish transaction만으로 refresh를 시작하지
않는다. outbox ACK는 이 대기의 조건이 아니다. 모든 기준을 처리하는 대기는 최초 진입에서
정한 5분 deadline을 공유하며 재시도마다 늘리지 않는다. 동기 파일·DB I/O까지 포함한 전체
처리 시간의 5분 보장은 아니다. 기한 초과, lease·source 변경, 취소 또는 미확정 결과는
검증 성공으로 승격하지 않는다.

자동 완료에서 같은 scope·필수 criterion의 **서로 다른 확정 검사 실패가 세 번**이면
기존 Task를 `awaiting_user`로 두고 작업 공간을 보존한다. 집계 대상은 `GitDiffCheckV1`의
완전한 sealed 결과와 종료 코드 2다. 치명적 Git 오류, 취소, 시간 초과, Interrupted,
미실행, 불완전 출력과 capture 누락은 확정 검사 실패로 세지 않는다. 같은 receipt의 재생,
finish 재시도와 ACK는 횟수를 늘리지 않는다. 최초 정책 판정도 영속화하므로 사람이 재개한
뒤 오래된 요청을 다시 처리해 Task를 중단시키지 않는다. 과거 scope, 바뀐 control·lease,
현재 Human 면제 및 선택 기준은 현재 Task를 중단시키지 않는다.

대기로 전환할 때 기존 실행 세션의 상태와 완료 상태도 `awaiting_user`로 보존한다.
Task·세션·최초 정책 판정·audit는 같은 DB transaction에 저장한다.
동일한 Running lease 세대와 준비된 thread를 유지하므로 기존 이슈 질문·재개 경로가
이 대기를 관찰할 수 있다. 자동 완료는 이 경우 planning refresh와 archive를 진행하지 않는다.

TUI가 저장소 커널 잠금을 가진 owner이면 headless 커널과 같은 호스트 검증 owner를 붙인다.
병렬 완료와 owner는 같은 handle을 나눈다. owner 초기화에 실패하거나 TUI가 owner가 아니면
검증은 사용할 수 없고, 필수 recipe가 있는 병렬 완료는 공식 완료를 보류한다. 자동 완료는
작업자 pool 잠금이 잠시 다른 작업에 잡혀 있으면 자기 완료 마감까지 다시 시도한다. 화면 조회와
사용자가 요청한 검증은 기다리지 않고 한 번만 시도한다.

Native 종료는 공유 owner의 실행 권한을 먼저 닫는다. 완료 worker가 서비스 참조를 보유해도
새 검증을 예약하거나 종료 후 실패 정책을 쓰지 못한다. 취소 대기는 continuation 잠금을
잡지 않으며 취소된 새 오류 분기가 실패 세션·미러 파일을 추가로 기록하지 않는다.
검증 예약·실패 정책·공식 완료 캡처의 짧은 저장은 기존 continuation과 병렬 epoch의
취소 경계에 함께 참여한다. 취소가 먼저면 새 저장을 거절하고, 저장이 먼저 승인되면
그 저장이 끝난 뒤 취소가 반환된다. 긴 검증 실행과 영수증 대기는 이 잠금 밖에서 진행한다.

검증 실패 1·2회나 미실행 사실 자체로 모든 Done 전이를 새로 차단하지는 않는다.
실제 source push·PR 생성·통합은 별도 전달 게이트가 현재 증거를 다시 판정한다.
Auto의 전달 허가는 별도 [Auto 전달 계약](issue-auto-delivery.md)을 따른다. Enforce·정책·작업별
허가가 필요하며, 사람 PR 리뷰를 생략하는 자동 통합에는 프로세스 opt-in도 필요하다.

## 기존 권한과 후속 화면

검증 요청이나 receipt 자체로 Done, dispatch, push, PR 생성, Integrate 또는 Auto 권한을
얻지 않는다. 별도의 [전달 게이트](task-delivery-evidence.md)는 기본 `observe`에서 판정을
기록하고, 명시적인 `enforce`에서 현재 호스트 검증 또는 Human 면제를 요구한다. 기준별
Human 면제는 기존 정확한 native 확인 대상으로만 허용하며 Delivery·Spec·Integrate 승인을
대신하지 않는다. Desktop 기준 카드에서 검증을 요청하고 증거를 열 수 있다.

회귀는 domain/SQLite 예약·finish 계약, fake worker 비동기 완료와 복구, 실제 임시 Git·파일,
공개 DTO·생성 타입·renderer 검증 및 이벤트 ACK 재전달을 다룬다. 실제 모델이나 사용자
저장소의 실행·증거 데이터를 시험 입력으로 사용하지 않는다. 실행한 SHA와 결과는 구현 PR에
기록한다.
