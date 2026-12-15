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
  `approve`는 계획 실행을 허용한다. `auto`와 `autoHandoff`는 `enabled`로 켜고 끈다.
- `pause`는 이후 작업을 보류한다. `resume`은 다시 진행한다. `stop`은 현재 작업의 중단을 요청하고
  `cancel`은 남은 목표를 취소한다. 둘 다 외부 프로세스 종료를 보장하지 않는다.
- `check`는 기존 실행을 재확인한다. 불명 상태를 새 턴으로 덮지 않는다.
  `retryNotSent`는 미전송이 확인된 경우에만, `confirmProcesses`는 실제 종료를 직접 확인한 경우에만 쓴다.
  `confirm`과 `rework`는 검증 결과에 따른 완료 확인과 보완 요청이다.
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
재조회한다. 새 목표는 기획 당시의 `auto`·`coordinate`를 기억해 같은 ID로 다른 설정을 보내면 거절한다.
처음 설정을 저장하지 않은 기존 목표는 현재 기록이 기준이다. 재요청으로 설정을 바꾸지 않는다.
같은 키로 다른 목표를 제어하지 않는다. 새 변경은 최신 `revision`과 새 키가 필요하다.

## 기존 대화 명령과의 차이

- Codex는 `akra kernel thread`의 `create_thread`, `list_threads`, `read_thread`,
  `submit_prompt`, `steer_turn`(현재 턴 지정)을 사용한다. `stop_all`은 모든 실행 턴에 적용된다.
  승인과 거절은 `akra kernel approval decide_approval`이다. Codex 턴별 모델 선택은 이 목표 명령과 별개다.
- 웹 대화의 `akra web submit`은 `model`, `reasoningEffort`를 받는다.
  `read`, `watch`, `interrupt`, `request-approval`은 기존 웹 절차와 승인 경계를 유지한다.
  웹 실행기가 지원하지 않는 조향을 새 전송으로 대체하지 않는다.
- `tests/goal_cli.rs`는 격리한 가짜 Gateway와 실제 CLI를, `chatgpt_shim/tests/goals.rs`는
  가짜 실행기와 실제 호스트의 두 연결을 검증한다. 설치본이나 실계정 검증을 뜻하지 않는다.
