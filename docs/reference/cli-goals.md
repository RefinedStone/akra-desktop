# CLI로 ADE의 ChatGPT 목표 다루기

`akra kernel goal`은 ADE와 같은 로컬 Gateway의 `chatgpt-poc` 호스트를 사용한다.
별도 실행기나 목표 저장소를 만들지 않는다. 호스트가 `goal/capabilities` v1을 지원하지 않으면
쓰기 전에 중단한다. 임의 주소나 계정으로 우회하지 않는다. 지원 입력은 `akra describe`의
`conversation_cli.goals`에서 확인할 수 있다.

기본 설치에서는 이 호스트가 꺼져 있다. [기존 호스트 설정](current-product.md)에 따라
Gateway 시작 시 `AKRA_CHATGPT_SHIM=1` 또는 `$AKRA_HOME/chatgpt-shim/enabled`가 필요하다.
조회는 Gateway를 시작하지 않는다. `akra gateway start --json`과 `akra web status`로
실행 상태를 확인한다. 목표 명령은 웹 로그인이나 실계정 승인을 대신하지 않는다.

## 빈 대화와 목표 생성

1. `akra kernel goal list_threads`로 대화를 고르거나 `models`와 `tool_hosts`에서
   선택지를 찾는다. 각각의 명령 앞에 `akra kernel goal`을 붙인다.
2. 처음부터 시작한다면 `akra kernel goal create_thread room.json`을 실행한다.
   아래 예시에서 `cwd`는 실제 존재하는 절대 디렉터리로 바꾼다. 모델과 추론 수준은 선택 사항이다.
   `akraToolHost`를 생략하거나 `null`로 놓으면 기본 도구도 연결하지 않는다.

```json
{"cwd":"C:/dev/project","requestKey":"room-start-example-01","model":"chatgpt-thinking","effort":"xhigh"}
```

3. 반환된 `thread.id`를 `akra kernel goal read_thread <threadId>`와 `akra kernel goal readiness <threadId>`로 확인한다.
   여기까지는 목표나 모델 턴을 생성하지 않는다. `read_thread`는 턴 본문을 제외한 대화 정보를 읽는다.
4. 실제 기획 턴을 허용할 때만 `akra kernel goal control plan.json`으로 요청한다.
   호스트가 등록된 웹 실행기와 로그인 계정을 확인하고, 기획을 접수하기 전에 계정 지문을 비공개로 고정한다.
   웹 실행기가 남아 있으면 CLI를 종료해도 해당 목표를 처리할 수 있다. 이후 계정이 바뀌면 첫 전송도 거절된다.
   `requestId`는 목표 ID가 된다(영숫자, `-`, `_`로 1~64자). `auto: true`는 유효한 계획의 자동 승인까지 허용한다.
   `verified: true`는 자동 실행이 사람 전용 완료 기준을 통과 처리하지 못하게 한다. 그 단계는 `confirm`을 기다린다.
   다음 단계도 커널이 승인된 순서와 선행 관계로만 고른다. 만들 때만 정하며, 기존 목표는 이 방식으로 바뀌지 않는다.
   `goal/capabilities`에 `verifiedGoals: true`가 없는 이전 Gateway에는 요청을 보내지 않고 거절한다.

```json
{"action":"plan","threadId":"<threadId>","requestId":"example-goal-01","goal":"변경 전후를 비교한다","auto":false}
```

## 변경·복구·결정 확인

`akra kernel goal list`에서 현재 `id`·`revision`·단계·실행 기록을 먼저 읽는다.
`akra kernel goal decisions <id>`는 해당 목표의 질문과 결정만 추린다.

`akra kernel goal status <id>`는 한 목표의 상태만 조회한다. 예: `akra kernel goal status example-goal-01`.
ID가 `--json`이나 `--human` 같은 옵션 이름이면 `akra kernel goal status --id=--json --human`처럼
`--id=ID`로 붙여 적는다. 마지막 `--human`은 출력 형식이다.
ADE와 같은 로컬 호스트의 목록에서 정확히 일치하는 ID 하나를 선택한다. 일치하는 목표가 없거나
둘 이상이면 오류로 종료한다. 목표 본문·단계 내용·다른 목표·호스트 토큰은 요약에 싣지 않는다.
Gateway가 조회 요청을 거절하면 RPC 오류 코드와 CLI 공통 안내만 표시하고 호스트의 상세 오류는 출력하지 않는다.

- `id`, `threadId`, `revision`, `phase`와 ADE의 진행 수치(`completed`, `total`)를 반환한다.
  계획이 없으면 두 수치가 0이다. 진행 수치만으로 최종 완료를 판단하지 않는다.
- `hasActive`, `processUnconfirmed`, `pendingEvidence`와 저장된 `recovery`(`state`·`nextAction`, 없으면 `null`)를 확인한다.
  이 명령은 `check`와 달리 실행을 재확인하거나 재시도하지 않는다. 종료 코드 0은 조회 성공이지
  실시간 연결·계정 일치나 작업 성공을 의미하지 않는다.

변경은 `akra kernel goal control <파일|->`에 JSON 객체 하나(최대 1 MiB)를 전달한다.

```json
{"action":"pause","id":"example-goal-01","revision":3,"requestKey":"pause-example-0001"}
```

- `edit`: `tasks`와 필요하면 `reason`을 보낸다. 단계별 `id`, `title`, `scope`,
  `deliverables`, `acceptanceCriteria`, `dependsOn`은 ADE와 같은 규칙을 따른다.
  완료 기준에 `changes-only:src,docs/a.md`를 쓰면 호스트가 그 단계에서 바뀐 파일을 직접 비교한다
  ([규칙](../plan/40-goal-orchestration.md#완료-기준과-검증-근거)).
  `approve`는 계획 실행을 허용한다. `auto`와 `autoHandoff`는 `enabled`로 켜고 끈다.
- `pause`는 이후 작업을 보류한다. `resume`은 다시 진행한다. `stop`은 현재 작업의 중단을 요청하고
  `cancel`은 남은 목표를 취소한다. 둘 다 외부 프로세스 종료를 보장하지 않는다.
- `check`는 기존 실행을 재확인한다. 불명 상태를 새 턴으로 덮지 않는다.
  `retryNotSent`는 미전송이 확인된 경우에만, `confirmProcesses`는 실제 종료를 직접 확인한 경우에만 쓴다.
  `confirm`과 `rework`는 검증 결과에 따른 완료 확인과 보완 요청이다.
  자동 실행이 꺼진 목표에서 Akra가 읽을 수 없는 `file:`·`contains:` 조건은
  `confirm`에 `unavailableConfirmed:true`를 추가해 직접 확인할 수 있다.
  외부 실행 종료를 먼저 확인해야 하며, 같은 시도의 조건을 다시 읽어 상태가 바뀌면 완료하지 않고 새 결과를 돌려준다.
  기계 기록은 `Unavailable`로 남고 별도의 사용자 확인 기록을 보존한다. 실패한 조건은 보완 요청이나
  일시적인 읽기 불가만으로 잊지 않으며, 기계가 통과를 확인해야 해제된다. 변경 범위·호스트·GitHub 조건은 이 경로에서 면제하지 않는다.
- `answer`는 사용자 답변인 `answer`를, `handoff`는 대상의 `threadId`를, `linkPr`는 `link`를 받는다.
  `advise`, 외부 게시 및 호스트 용량 변경은 이 명령의 범위가 아니다.

`answer`, `cancel`, `confirm`, `confirmProcesses`, `retryNotSent`는 `confirmed:true`와
터미널에서 요청 내용을 검토한 사람의 확인 문구가 필요하다. 파일 입력을 사용한다.
`rework`도 종료 확인이 필요하면 같은 절차를 따른다. `handoff`, `linkPr`, `stop`에도
`confirmed:true`가 필요하다. 이 값은 권한이나 외부 승인을 대신하지 않는다.

새 작업을 시작하기 전에는 대화의 로그인·계정 준비 상태를 확인한다. 중단·일시정지·취소·재확인과 자동 실행·자동 인계 해제는
준비 상태가 나빠도 요청할 수 있다. 최종 판단과 버전 검사는 호스트가 한다. 접수는 완료가 아니다.
응답을 받지 못하면 먼저 목록을 다시 확인한다. 빈 대화와 목표 변경은 같은 입력과
같은 `requestKey`(영숫자 또는 `-_:.`로 16~128자), 기획은 원래 `requestId`와 같은 입력으로만
재조회한다. 새 목표는 기획 당시의 `auto`·`coordinate`·`verified`를 기억해 같은 ID로 다른 설정을 보내면 거절한다.
처음 설정을 저장하지 않은 기존 목표는 현재 기록이 기준이다. 재요청으로 설정을 바꾸지 않는다.
같은 키로 다른 목표를 제어하지 않는다. 새 변경은 최신 `revision`과 새 키가 필요하다.

### 목록과 표시 상태의 경계

- 호스트는 저장된 목표를 통째로 반환하지 않는다. [허용한 조회 필드](../../crates/services/src/application/service/goals/wire.rs)만
  최근 목표부터 반환한다. 저장된 `target`·`active`·`last`와 이어가기의 `remaining`·`sequence`는 제외한다. 사용자가 작성한 목표·단계·결정·이력은
  목록에 포함되므로 외부 공유용 요약이 아니다.
- `goals`는 필수다. `projects`는 프로젝트가 있을 때의 집계이고, `replayed`는 해당 요청 키로 변경을 이미 반영했는지 나타낸다.
  둘 다 승인 또는 작업 성공의 근거가 아니다. 키 없는 기존 Desktop 요청도 유효하며, 호스트 한도 변경은
  목표 버전과 별개인 `capacity.revision`(0 포함)을 `hostRevision`으로 보낸다.
- [Desktop 응답 파서](../../desktop/src/renderer/session/goalSnapshot.ts)는 모르는 추가 필드를 무시한다.
  손상된 필수값·모르는 실행 상태는 조회 오류로 처리한다. 화면용 목표 배열은 그 뒤에 만든다.
  PR 머지 기록과 별도의 검토 승인, 사람이 확인해야 하는 조건을 구분한다.
- 파일 직접 확인은 `userConfirmedFiles: [{taskId, confirmedAt, criteria}]`로만 투영한다. 전체 내부 검증 원장은
  반환하지 않는다. `verification.unresolvedFailures`는 아직 기계 통과로 해제되지 않은 조건 인덱스다.
  직접 확인 또는 실패 기억을 사용하는 원장은 schema 5가 필요하므로 이전 실행기가 다시 쓰지 못한다.
- [공유 합성 사례](../../tests/fixtures/goal_contract_v1.json)의 `snapshot`은 Rust 서비스의 목록 응답과
  TypeScript 파서, 실제 Electron 창·preload·IPC를 거치는 모사 Gateway 시험이 함께 사용한다.
  `scenarios`는 실행 정책과 투영 시험을 대조할 사례 이름이며 응답에 포함하지 않는다.

## 기존 대화 명령과의 차이

- Codex는 `akra kernel thread`의 `create_thread`, `list_threads`, `read_thread`,
  `submit_prompt`, `steer_turn`(현재 턴 지정)을 사용한다. `stop_all`은 모든 실행 턴에 적용된다.
  승인과 거절은 `akra kernel approval decide_approval`이다. Codex 턴별 모델 선택은 이 목표 명령과 별개다.
- 웹 대화의 `akra web submit`은 `model`, `reasoningEffort`를 받는다.
  `read`, `watch`, `interrupt`, `request-approval`은 기존 웹 절차와 승인 경계를 유지한다.
  웹 실행기가 지원하지 않는 조향을 새 전송으로 대체하지 않는다.
- `tests/goal_cli.rs`는 격리한 가짜 Gateway와 실제 CLI를, `chatgpt_shim/tests/goals.rs`는
  가짜 실행기와 실제 Gateway 세션의 두 연결을 검증한다. 설치본이나 실계정 검증을 뜻하지 않는다.
