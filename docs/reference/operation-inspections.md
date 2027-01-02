# 운영 상태만 조회하기 (#3723)

```sh
akra kernel inspect fleet --workspace .
akra kernel inspect issue-handoff --workspace . --repository sample/widgets --number 42
```

두 명령은 같은 OS 사용자의 **이미 실행 중인 로컬 Gateway**에 요청 하나를 보낸다.
전용 로컬 제어 연결(`/host/akra-control`)을 쓴다. Gateway가 없다고 자동으로 시작하거나
Codex app-server와 연결을 열거나 저장소 커널에 새 클라이언트를 붙이지 않는다.
기본 출력은 JSON이고, 앞이나 뒤에 `--human`을 붙이면 읽기용이다. 명세는
`akra describe`의 `cli_output.inspections`에 있다. 종료 코드 0은 조회 성공이지 작업 완료가 아니다.
두 Gateway 조회 실패 시 종료 코드 1이다. 빈 목록으로 바꾸거나 Gateway의 오류 원문을 내보내지 않는다.
아래 오류 구분은 조회 처리기에 도달한 명령에 적용한다. 전역 인자 검사는 표준 CLI 오류를 따른다.

- 조회 중 `error.kind: rpc`이면 응답의 숫자 `error.code`를 보존한다. 명세에 있는 커널 코드는
  `errors`의 다음 행동을 따른다. `-32012`는 실행 중인 커널의 주의 항목을 읽지 못한 경우다.
  이슈 인계의 `-32000`은 정책 거절과 원격 조회 실패 등을 하나로 표시한다. 둘을 임의로 구분하지 않는다.
- `gateway_unavailable`은 로컬 연결·응답 실패, `workspace_unavailable`은 확인할 수 없는 저장소 신원·런타임,
  `local`은 입력·설정·응답 형식 등 로컬 검사 실패다. 오류 번호가 없거나 숫자가 아닌 응답도 연결·응답 실패로 취급한다. 없는 원격 번호를 만들지 않는다.

| 명령 | ADE와 같은 원본 | 출력과 경계 |
| --- | --- | --- |
| `fleet` | `useFleetAttention.ts`가 저장소마다 조회하는 `akra/kernel/fleet_attention` | 저장소 하나의 `kernel`, `items`. 커널을 켜지 않는다. 꺼진 커널은 저장소의 기록으로 답한다. 승인·작업·PR 등의 원인, 대상, 판과 다음 행동을 유지한다. 명령문·작업명·오류가 섞일 수 있는 `summary`와 `subject.issue.project_scope.workspace_dir`는 `[redacted]`로 바꾼다. 커널이 있었던 적이 없거나, 꺼진 커널에 끝나지 않은 작업·잘못된 계획·PR 검증·이슈 결정이 있거나, 다른 프로세스가 커널을 가지고 있을 수 있으면 오류다. |
| `issue-handoff` | `githubProjects.ts`의 `akra/issue/handoffCopy` | **GitHub를 조회한다.** 지정한 저장소의 설정에 따른 단일 GitHub HTTPS·SSH push 주소에서 대상 이름을 결정한다. 프로젝트 정책과 생성·게시 장부를 검사한 `sharedCopy.title`·`sharedCopy.body`만 반환한다. 승인 상태가 불명확하거나 기존 승인본과 다르면 인계하지 않는다. |

`fleet`은 여러 경로를 자동 탐색하지 않는다. 필요한 저장소마다 호출하고 오류를 따로 표시한다.
빈 목록은 반환된 항목이 없다는 뜻이지 각 원본(예: PR 등록 제안)을 모두 확인했다는 보장은 아니다.
결과는 로컬 사용자용이다. ID·서버 식별자가 남으므로 그대로 외부에 공유하지 않는다.

### 이슈 대상과 권한

- ADE Projects는 선택 항목의 저장소와 `origin`의 fetch 주소가 일치하는 폴더를 찾는다. 없으면
  폴더 없이 조회할 수 있다. CLI는 **명시한 폴더와 저장소가 필수**다. `--repository`가 설정된
  GitHub push 대상과 다르면 조회하지 않는다. CLI와 Gateway 제어 경로가 각자 다시 확인하므로
  두 프로세스의 설정이 다른 곳을 가리켜도 거절한다. `-c`로 덮어쓰거나 `origin`으로 대체하지 않는다.
  예를 들어 fetch는 원본, push는 포크라면 원본 저장소의 같은 번호를 이 폴더로 조회하지 못한다.
  폴더와 원격 대상이 모두 같을 때 두 입구의 정책·장부 범위가 같다.
- 프로젝트를 ADE 등에서 먼저 초기화해야 한다. CLI와 제어 연결 모두 기존 Git 식별자와 프로필
  런타임을 확인한다. 초기화되지 않았다고 새로 만들지 않는다. 인계 중 기존 서비스가 게시 잠금과
  저널을 사용하므로 잠금 파일 등 로컬 부수 효과가 있을 수 있다.
- GitHub 이슈를 읽을 뿐 게시·AI 전송·Vault 복호화·승인·검증 취소·머지는 하지 않는다.
  공유본도 외부 전송 전 직접 확인한다.

## GitHub 초안의 로컬 검사

```sh
akra kernel inspect issue-preview --workspace . --repository sample/widgets --stdin < draft.json
```

이 명령은 **Gateway에 접속하지 않는다.** 이미 초기화된 대표 checkout 루트와 설정된 단일
GitHub push 대상이 일치해야 한다. 링크된 다른 작업 트리, 하위 폴더, 미초기화 저장소,
접근 권한이나 경로를 검증할 수 없는 관리 디렉터리는 거절한다. 미리 보기와 이슈 인계 모두
GitHub HTTPS·SSH push 주소가 하나일 때만 허용한다. 공백 행, 쿼리·프래그먼트, 잘못된 경로는 거절한다. 실제 이슈를 불러오지 않으므로 이슈 번호는 필요 없다.

입력은 터미널이 아닌 표준 입력으로 받은 UTF-8 JSON 한 건(최대 64 KiB)이다. 예시:

```json
{"title":"테스트","body":"## 완료 기준\n- 두 번 확인","spans":[{"field":"title","start":0,"end":3,"class":"name"}]}
```

- 필수: 문자열 `title`, `body`. 선택: 가정할 라벨 `expectedLabels`(최대 100개), `spans`(최대 128개).
  각 구간은 `field`(title 또는 body), UTF-16 단위의 `start` 이상~`end` 미만, 선택적 `class`
  (secret, name, path, log)다. `field`와 `class`는 문자열만 허용한다. 분류가 없으면 `class`를 생략한다. 승인·`decision`·알 수 없는 필드는 거절한다.
- ADE의 GitHub 편집 미리 보기와 같은 정책·템플릿·마스킹·준비 검사를 사용한다.
  `status`는 requirements_met, validator_absent, invalid, needs_confirmation, invalid_span 중 하나다.
  `readiness`는 ready, needs_info, unknown, cannot_assess 중 하나다. 해당할 때만 복원용 표식(제거된 비밀값은 제외)·검증 오류·
  보류 구간·누락 항목 개수 또는 평가 불가 사유 코드가 있다. 원문·공유본·해시·승인값은 출력하지 않는다.
- 종료 0은 **요건 충족과 준비 검사 통과**만 의미한다. 예컨대 가정한 라벨이 `akra:hold`여도
  내용 요건을 만족하면 0일 수 있다. 실행·사람 확인 관문은 그대로 유지된다.
- 입력 형식·저장소 범위·기본 설정이나 공개 정책(`issue-policy.toml`)을 읽지 못하면 오류 1이다.
  미리 보기에서 필수 항목 누락, 템플릿 부재, 사용자 확인 필요 또는 자동화 준비 평가 불가
  (예: 잘못된 `issue-automation.toml`에 따른 `policy_blocked`)를 반환하면 2다.
  코드 검증기는 실행하지 않는다. 통과해도 게시나 모델 전송 승인이 아니며 모든 민감 정보가 감지됐다는 보장이 아니다.
- Jira의 원격 필드 조회, 생성 의도, 이슈 열기·재확인, 검토 위임, 게시, Vault와 저널은 사용하지 않는다.
  실제 게시는 대상·편집 기준·정책·템플릿·공유본에 묶인 사람 확인과, 응답 유실 시 기존 의도 재조회가 별도로 필요하다.

## Git 작업 영수증

`akra kernel inspect git-operations --workspace .`는 ADE와 같은 저장소별 Git 작업 일지를 읽는다.
다른 checkout도 같은 저장소의 일지를 공유한다. 작업이 기록된 폴더와 선택한 폴더는 ADE의 경로 비교 규칙을 따른다.
경로 별칭을 같은 자리라고 추정하지 않는다. 기존 신원과 권한이 확인된 runtime만 사용한다.
Gateway·모델·원격에 연결하거나 DB·마커·일지를 만들거나 수정하지 않는다.
Windows의 기존 일지 파일에는 소유자 외 로컬 기본 Administrators와 LocalSystem만 허용한다.
그 외 주체나 다른 객체를 가리키는 파일은 거절한다. 관리 디렉터리의 소유자 전용 검사는 그대로다.

- 종료 0, `complete`: 온전히 읽힌 기록이다. `missing`은 확인한 runtime에 일지 파일 자체가 없다는 뜻이다.
  보존된 일지 중 최대 50개 작업이다. 빈 목록을 '진행 중인 작업이 없음' 또는 '과거 작업이 없음'으로 해석하지 않는다.
- 종료 2, `partial`: 깨진 행 또는 끝이 잘린 행이 있다. 정상 행의 마지막 기록만 보여 주며 되돌리기 후보는 `null`이다.
  `limit_exceeded`는 최대 8 MiB 또는 2,000행을 넘는 일지로, 기록을 반환하지 않는다.
- 종료 1: 경로·권한·읽기 오류는 `workspace_unavailable` 또는 `journal_unavailable`이다.
  결과가 없었던 성공으로 바꾸지 않으며, 오류 원문을 출력하지 않는다.
- 영수증에는 작업 ID·종류·마지막 기록 상태·같은 작업 폴더 여부·되돌리기 후보 여부만 있다.
  후보라는 사실은 실행 가능성, 사용자 승인, 현재 Git 상태가 같음 중 어느 것도 보장하지 않는다.
  작업 계획·실행·되돌리기·복구는 제공하지 않는다.

## 격리 검증

`cargo test --locked --test operations_cli`는 임시 Git·프로필에서 공개 실행 파일을 호출한다.

- 실제 로컬 저장소: 계획 생성 재시도 시 동일 접수 ID와 작업 하나, 키 충돌 거절, 접수 이력과
  단건 조회 일치, 이슈·위임·PR 결과 읽기, 실행 중인 커널이 없을 때의 거부.
- 가짜 Gateway: 실제 로컬 IPC에서 요청 메서드·인자·횟수 확인, 다른 remote 선택, 재접속,
  비정상 응답과 오류에서 원문 제외. GitHub·실계정·모델을 호출하지 않는다.
- `cargo test --locked --lib control_inspections_never_open`: Codex 비가용 상태의 실제 Gateway 세션에서
  upstream 연결 0회, 활성 커널 조회·인계 성공과 범위 누락·미초기화·허용 외 메서드 거절.
  다른 소유자·저장소와 fetch 전용 원격은 인계 서비스 호출 전에 차단한다.
- 실제 인계 서비스의 마스킹·게시 승인 검사와 실행 중인 커널만 조회하는 규칙은 별도 계약 시험이다.
  CLI와 실계정을 연결한 인수 결과로 해석하지 않는다.

- 로컬 초안: 입력 전에 준비한 Git·프로필의 파일, 디렉터리, 수정 시각과 파일 내용을 매 호출
  전후 비교한다. 저장소·권한 필드·손상된 정책·누락 요건 거절 및 같은 입력 재검사를 포함한다.
  `cargo test --locked --lib github_preview_without_writers`는 ADE 서비스의 전체 미리 보기와
  쓰기 객체를 조립하지 않은 경로의 같은 입력 결과를 비교한다.
