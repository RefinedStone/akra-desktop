# ADE와 CLI의 운영 기능 대조 (#3723)

아래는 호출 경로의 대조표다. 경로가 있다는 사실만으로 설치본이나 실제 계정에서의 동작을 보증하지 않는다.
`akra describe`의 `commands`와 `queries`에서 입력 필드·부수 효과·완료 의미를 확인한다.
커널 명령은 `akra kernel <scope> <name>`, 조회는 `akra kernel query <name>` 형식이다.
`--workspace <directory>`로 대상 저장소를 고른다. 접수 응답과 작업 완료는 서로 다르다.

| ADE에서 하는 일 | CLI 경로 | 경계와 남은 검증 |
| --- | --- | --- |
| 병렬 설정, 작업 큐 | `parallel enable_parallel`, `parallel disable_parallel`, `parallel save_parallel_agent_profiles`; `planning create_task`, `planning update_task`, `planning delete_task`, `planning hand_over_work`; `query parallel`, `query planning`, `query list_tasks` | 기존 커널 계약. 설정 저장과 실제 워커 시작은 다르다. 여러 저장소의 `fleet_attention`은 한 저장소의 `query attention`과 다르다. |
| 위임 실행 | `delegation submit`, `delegation status <id>`, `delegation wait <id>`, `delegation result <id>`, `delegation cancel_delegation`, `delegation retry_delegation` | 기존 위임 작업을 ID로 관찰한다. 결과가 불명이라고 새 키로 실행을 반복하지 않는다. |
| 이슈 운영 | `query issues`, `query issue`, `query issue_automation`; `issue sync_issues`, `issue track_issue`, `issue hold_issue`, `issue release_issue`, `issue steer_issue`, `issue cancel_issue_work` | 기존 자동화와 ADE 문서 편집은 별개다. `issueDraft.ts`와 `issueCreation.ts`의 게시·재확인은 이 명령들로 대체되지 않는다. |
| GitHub 이슈 초안 검사 | [`inspect issue-preview`](operation-inspections.md#github-초안의-로컬-검사) | ADE의 GitHub 편집 미리 보기와 같은 규칙으로 검사한다. 결과는 상태와 개수뿐이다. 새 이슈 생성 의도·Jira·승인·게시·원문 조회는 제외한다. |
| PR 운영 | `pull_request decide_pr_creation_offer`, `query pr_review_result --number <n>`; 별도 `akra status --pr <n>` | 등록 제안에 대한 결정·결과 조회다. 임의 PR 작성·승인·머지 권한이 아니다. |
| 실행 내역과 로그 | `history --after <sequence> [--limit <n>] [--wait]`, `operation <op_id> [--wait]`, `query task_result`, `query handed_work`, `query task_usage`, `query task_evidence` | 커널 기록·결과와 원문 로그를 구분한다. 저장소와 기록 스트림을 대조하고, [로그 공개 범위](bidirectional-control.md#11-로그-조회-범위-c11-3748)를 넓히지 않는다. |
| Git 작업 영수증 | `inspect git-operations` | [기존 작업 일지의 상태만](operation-inspections.md#git-작업-영수증) 조회한다. 작업 계획·실행·되돌리기 허가는 아니다. |
| 등록된 Git 작업 트리·충돌 확인 | `workspace worktrees` | ADE의 `GitGraphPort`에서 같은 저장소에 등록된 작업 트리를 읽는다. 진행 중인 작업과 충돌 수는 **선택한 작업 트리**의 값이다. 등록 여부가 Akra 할당·점유·정리 허가를 뜻하지 않는다. |
| 새 대화용 격리 공간과 복구 목록 | [`workspace prepare`, `workspace get`, `workspace inventory`](conversation-workspace.md) | `isolatedWorkspace.ts`와 `workspaceInventory.ts`의 준비·조회 경로. 워커 풀, 일반 Git 작업의 계획·실행·되돌리기(`gitOperations.ts`)와 별개이며 삭제 권한을 주지 않는다. |

## Git에 등록된 작업 트리 확인

```sh
akra kernel workspace worktrees --workspace .
akra kernel workspace worktrees --workspace ../other-checkout
```

- ADE 그래프 첫 페이지의 `head`, `refsDigest`, `worktrees`(경로·커밋·브랜치)와 현재 경로의
  `operationInProgress`, `conflictedFiles`만 반환한다. `branch: null`은 브랜치가 없는 상태다.
  커밋 본문·작성자·충돌 파일명·reflog 원문은 출력하지 않는다. 경로·브랜치명도 공유 전 확인한다.
- Git 작업 트리 목록은 NUL로 구분해 경로 안의 줄바꿈을 보존한다. 아직 커밋이 없으면 해당
  작업 트리의 head는 null이다. UTF-8로 표현할 수 없는 목록은 다른 경로로 바꾸지 않고 거절한다.
  충돌 수는 Git 인덱스의 경로 바이트를 기준으로 같은 파일의 여러 충돌 단계를 한 번만 센다.
- 작업 진행 상태를 읽기 전의 참조 지문과 그 뒤 그래프의 참조 지문을 비교한다. 지문이 다르거나
  Git 조회가 실패하면 종료 코드 1이다. 잠금이나 원자적 스냅샷은 아니다. 작업이 진행되는
  동안 상태는 바뀔 수 있다. 지문에 충돌 수·작업 진행 상태·일반 파일 변경은 포함되지 않는다.
  충돌 수 0은 변경이 없다는 뜻이 아니다.
- `workspace inventory`는 대화용으로 따로 만든 공간의 장부다. Git 등록 목록은 이 장부와 다르다.
  어느 쪽도 작업 트리를 지우거나 승인 없이 바꾸지 않는다. 일반 Git 변경은 ADE의 계획, 기대 상태,
  확인과 저널을 따르며 이 조회로 우회할 수 없다.

## 검증한 동작과 남은 차이

Windows의 임시 저장소·프로필에서 공개 CLI를 매번 새 프로세스로 실행했다. 아래에서 **계약 시험**은
커널·Gateway 시험을 뜻하며, CLI로 같은 동작이 된다는 증거와 구분한다.

| 영역 | 확인한 결과 | 아직 확인하지 않은 것 |
| --- | --- | --- |
| 큐·병렬 | 같은 키로 `create_task` 두 번 → 같은 `op_id`, `replayed: true`, 활성 작업 1개. 다른 본문은 `-32014`. `list_tasks`와 `planning` 재조회 성공. Gateway 없이 `query parallel`은 실패하고 빈 보드로 위장하지 않았다. | 실행 중인 워커의 명령·승인과 여러 저장소의 Fleet 조회. 실행 중인 저장소만 읽는 동작은 Gateway 계약 시험에서 따로 확인했다. |
| 이슈·PR | `issues`, `issue_automation`, `delegations` 조회 성공. `pr_review_result`는 origin이 없으면 실패, 임시 GitHub 형식의 origin을 설정한 뒤 로컬에 리뷰가 없는 결과를 두 번 확인했다. | 실제 계정의 원격 게시·승인·인계. 공유본을 바꾼 뒤 인계를 보류하는 동작은 서비스 계약 시험이다. |
| 이력 | `history`와 `operation`에서 같은 작업을 찾았다. 실행 중인 커널의 기록 스트림 복구와 승인 본문 제외는 계약 시험에서 확인했다. | 저장 전용 경로의 응답에는 `stream`이 없을 수 있다. 커널 실행을 넘겨 같은 순번만으로 재개하지 않는다. 원문 로그는 검증하거나 공개하지 않았다. |
| Git 작업 트리 | 원래 저장소와 분리된 체크아웃이 함께 나왔다. 원래 저장소에 충돌을 만들자 해당 작업 트리에서만 병합 진행·충돌 1건이 보였다. CLI로 재조회한 뒤에도 충돌과 로컬 변경이 남았다. | 실제 작업자의 Git 변경, 되돌리기, 자동 정리는 하지 않았다. |
| 격리 공간 | 실제 ADE의 `IsolatedWorkspaceStarter`와 `readWorkspaceInventory`에 CLI 결과를 연결했다. 시작 직전 중단 후 같은 요청으로 읽자 동일 기록 하나가 남았다. | 테스트에서 Gateway 요청 함수를 CLI 호출로 대체했다. 설치본 간 인계나 실제 대화 시작 시험은 아니다. |

## 격리 검증

- `cargo test --locked --test kernel_cli --test conversation_workspace_cli`: 공개 실행 파일의 출력,
  임시 Git 저장소와 독립 프로필에서의 준비·거부·중복·재접속·보존.
- `cargo test --locked --lib conversation_workspace`: 공통 준비 서비스·저장소와 Gateway 경계.
- 이 시험은 실계정 이슈 게시, PR 작업, 워커·모델 실행이나 설치본 검증을 하지 않는다. 다른 운영 경로는
  별도로 동일한 요청의 거부·중복·재접속 및 권한 경계를 대조해야 한다.
