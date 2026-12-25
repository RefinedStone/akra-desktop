# 새 사용자 대화의 작업 공간 준비

Gateway의 로컬 연결에서 새 대화용 Git worktree를 먼저 준비하고 같은 요청 ID로 다시 찾을 수 있다.
이 API의 소유자는 **사용자의 준비 요청**이다. `Prepared`는 Git 공간의 준비가 확인됐다는 뜻이며,
대화 생성이나 `thread/start` 성공, thread 소유권 확정을 뜻하지 않는다.

## CLI에서 같은 작업 공간 사용하기 (#3723)

```sh
akra kernel workspace get --workspace . --request-id review-1
akra kernel workspace prepare --workspace . --request-id review-1 --base-commit "$(git rev-parse HEAD)"
akra kernel workspace inventory --workspace .
```

위 예시의 `prepare`는 **새 Git 브랜치와 worktree를 만든다.** 첫 시도에 사용한 전체 SHA를 보관한다.
실패·응답 유실 뒤에는 먼저 같은 저장소에서 `get`을 호출하고, 재시도가 필요하면 현재 HEAD가 아닌
**처음의 SHA와 같은 요청 ID**를 사용한다. `prepared`로 확인될 때만 준비 명령의 종료 코드가 0이다.
`preserved`면 종료 코드 1과 함께 보존 기록을 돌려준다. `get`은 상태를 변경하지 않으며, 기록이 없으면
종료 코드 0과 `null`을 돌려준다. 단, Git 작업 트리를 확인할 수 없으면 `get`과 `inventory` 모두
빈 결과가 아니라 오류를 돌려준다. Git 저장소에 준비 기록이 없을 때와 구분하기 위해서다.

`inventory`의 다음 페이지는 `--after=<nextAfter>`로 읽는다. `--review`, `--human`, `-c`처럼 옵션으로
해석될 수 있는 ID는 준비·조회 시 `--request-id=--review`, 다음 페이지 조회 시 `--after=--review`처럼
반드시 붙여 쓴다. 일반 ID는 기존처럼 옵션과 값을 띄어 써도 된다.

세 명령은 Gateway를 기동하지 않고 ADE의 로컬 `ConversationWorkspacePort`와 같은 저장소별 잠금을
사용한다. 대화·모델 턴을 시작하거나 공간을 삭제하지 않는다. 기본 출력은 ADE 응답의 `result`에
해당하는 JSON이다. `--json`과 `--human`도 쓸 수 있다. 원격 공유 전에는 저장소·작업 경로와 요청 ID를
가린다. 명세는 `akra describe`의 `conversation_cli.workspace`, 다른 운영 명령의 범위는
[CLI 운영 기능 대조표](cli-operations.md)에 있다.

## 준비와 조회

`akra/conversationWorkspace/prepare`의 params는 다음 세 값이다.

```json
{
  "cwd": "/absolute/repository",
  "requestId": "new-conversation-2026-11-26-1",
  "baseCommit": "0123456789abcdef0123456789abcdef01234567"
}
```

`baseCommit`은 그 저장소에서 실제로 존재하는 전체 커밋 SHA여야 한다. `requestId`는 1~128자의
ASCII 영문자·숫자·`-`·`_`만 허용한다. 하나의 사용자 시작 시도는 응답 유실, 재연결, 재시작 후에도
같은 ID를 사용해야 한다. 같은 ID에 다른 기준 커밋을 지정하면 거절한다.

응답에는 `requestId`, `repositoryDir`, `workspaceDir`, `branch`, `baseCommit`, `state`, `reason`이
있다. `akra/conversationWorkspace/get`은 `{ "cwd": "/absolute/repository", "requestId": "..." }`를
받아 마지막으로 저장한 기록 또는 `null`을 반환한다. 조회는 없는 runtime, 저장소 marker, DB를 만들지
않는다. 조회 기록은 마지막 확인 상태이며, 이후 사용자가 파일을 지우거나 Git을 바꿨는지 다시 검사한
결과는 아니다. `prepare` 재시도가 실제 공간의 신원을 다시 확인한다.

## 재시도와 보존

| 상태 | 뜻과 재시도 동작 |
| --- | --- |
| `preparing` | Git 생성 전에 소유 요청·경로·브랜치를 durable commit했다. 재시작 시 동일 경로가 같은 저장소·브랜치·기준 커밋으로 준비됐으면 `prepared`로 복구한다. |
| `prepared` | 등록 경로·Git common directory·worktree root·브랜치를 확인했다. 이후 사용자의 새 커밋이나 dirty 파일은 유지한 채 같은 공간을 돌려준다. |
| `preserved` | 생성이 완결되지 않았거나 경로·브랜치의 신원을 확인하지 못했다. 해당 요청과 공간을 보존하고 새 공간으로 교체하지 않는다. 첫 구현에는 자동 정리나 강제 재생성이 없다. |

SQLite 예약 잠금이 같은 저장소의 준비 작업을 프로세스 사이에서 직렬화한다. 준비 기록은 별도 DB에서
Git 부작용보다 먼저 commit한다. 공간은 저장소의 private runtime 아래 `conversation-workspaces/`에
요청 ID의 SHA-256 이름으로, 브랜치는 `akra-conversation/<같은 이름>`으로 생성한다. 기존 소유 기록 없이
동명 브랜치나 목적지가 있으면 채택하거나 삭제하지 않는다.

기존 Git 쓰기 guard를 사용하므로 실행 가능한 저장소 설정, `core.worktree` 우회, 대상 커밋의 LFS 등
content filter가 필요한 체크아웃은 거절한다. hook과 submodule 자동 실행은 기존 guarded subprocess
규칙을 따른다. 작업 공간은 worker pool의 reset/clean 수명 주기에 편입하지 않는다.

## Desktop 의 표시

공간의 폴더 이름과 브랜치 이름은 해시이므로 Desktop은 그대로 보이지 않는다. 경로의 `projects/<이름>-<해시>`에서
저장소 이름을 읽고, 브랜치는 "격리 공간"으로 쓴다. 사이드바는 이름과 Git 원격 주소가 모두 같은 폴더가
하나이면 그 폴더에 대화를 넣는다. 없거나 둘 이상이거나 원격 주소가 없으면 저장소마다 따로 묶는다. 따로 묶은
칸에는 "새 스레드" 단추가 없다: 저장소의 폴더를 모르고, 다른 대화의 공간에서 시작하면 격리가 깨진다. 사용자가 바꾼 브랜치 이름과 전체 경로(풍선 도움말)는
그대로 보인다. "새 스레드"의 폴더 목록에는 격리 공간이 없다.

## 재시작 뒤 복구 후보 조회

Desktop Home에서 저장소를 선택하고 **격리 공간 복구 목록**을 열면, Gateway의 읽기 전용
`akra/conversationWorkspace/inventory`가 저장된 준비 기록과 현재 보존 사유를 표시한다. 목록은
재검토할 할당 기록이지, 고아가 확정된 공간이나 삭제할 공간의 목록이 아니다. 연결 실패나 응답 유실 뒤에도
기록이 남는다. 같은 준비 ID로는 `get` 또는 `prepare` 재시도를 할 수 있다.

첫 페이지에는 `{ "cwd": "/absolute/repository", "after": null }`을 보낸다. 응답의 `nextAfter`가
`null`이 아니면 같은 저장소의 다음 요청에 그 값을 `after`로 보낸다. 항목에는 저장된 `record`,
현재 확인한 `currentHead`(확인할 수 없으면 `null`), `reasons`, `cleanupAllowed`가 있다.
`items: []`는 이 페이지에 기록이 없다는 뜻이다. 조회 실패는 오류이며, 정리 보류는 사유가 붙은 목록
항목으로 표시된다. 둘 다 빈 목록으로 표시하지 않는다. 이 공간에서 연 대화가 Desktop 목록에 있으면 그 제목과
"대화 열기"를 보인다. 이것은 찾아가는 길이며 소유권의 증명이 아니다.

| `reasons` | 뜻 |
| --- | --- |
| `thread_ownership_unconfirmed`, `remote_retention_unconfirmed` | 대화 소유권과 원격 보관을 확인하지 않았다. 모든 항목에 붙는다. |
| `preparation_not_confirmed` | 마지막 저장 상태가 `prepared`가 아니다. |
| `workspace_missing`, `workspace_identity_unconfirmed` | 경로가 없거나 등록된 worktree의 신원을 확인할 수 없다. 준비 기록은 남는다. |
| `branch_changed`, `head_changed` | 현재 브랜치 또는 HEAD가 준비 기록과 다르다. |
| `tracked_changes` | 추적 파일에 커밋되지 않은 변경이 있다. |
| `git_operation_in_progress` | Git 작업이 진행 중이거나 준비한 브랜치가 사용 중으로 표시된다. |
| `untracked_files_unconfirmed`, `workspace_status_unconfirmed` | 미추적 파일은 검사하지 않거나 현재 Git 상태를 확인할 수 없다. |

`cleanupAllowed`는 항상 `false`다. 추적 파일이 깨끗하거나 원격 추적 ref가 로컬에 있어도 정리 권한이
생기지 않는다. 이 조회는 thread를 연결하거나 작업 공간을 삭제하지 않는다. 향후 정리 경로가 생겨도
이전 목록 응답을 승인으로 사용하지 않고, 삭제 직전에 소유권·파일·원격 상태를 다시 확인해야 한다.

## 검증

```text
cargo test --locked --test conversation_workspace_cli
cargo test --locked --all-features --lib conversation_workspace
node scripts/agent-plan.mjs
```

첫 명령은 매번 새 CLI 프로세스로 격리 저장소의 준비·조회·충돌·보존·재접속을 확인한다.
두 번째 명령은 실제 임시 Git 저장소와 private SQLite를 사용해 재시도, 동시 중복 요청, 준비 기록 재시작 복구,
dirty 파일·새 커밋 보존, 누락된 경로의 목록 조회, 미소유 목적지, 스키마 오류, 기존 쓰기 guard와 로컬
Gateway 경계를 확인한다. Desktop의 `desktop/test/e2e/workspace-recovery.mjs`는 보존 사유, 페이지
이동, 잘못된 정리 허가 응답 거부, 화면을 다시 연 뒤 재조회를 확인한다.
planner가 출력한 플랫폼별 검증도 함께 실행한다. 모델 턴은 호출하지 않는다.
