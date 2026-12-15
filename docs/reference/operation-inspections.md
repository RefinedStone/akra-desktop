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
실패 시 종료 코드 1이다. 빈 목록으로 바꾸거나 Gateway의 오류 원문을 내보내지 않는다.
아래 오류 구분은 조회 처리기에 도달한 명령에 적용한다. 전역 인자 검사는 표준 CLI 오류를 따른다.

- 조회 중 `error.kind: rpc`이면 응답의 숫자 `error.code`를 보존한다. 명세에 있는 커널 코드는
  `errors`의 다음 행동을 따른다. `-32012`는 실행 중인 커널의 주의 항목을 읽지 못한 경우다.
  이슈 인계의 `-32000`은 정책 거절과 원격 조회 실패 등을 하나로 표시한다. 둘을 임의로 구분하지 않는다.
- `gateway_unavailable`은 로컬 연결·응답 실패, `workspace_unavailable`은 확인할 수 없는 저장소 신원·런타임,
  `local`은 입력·설정·응답 형식 등 로컬 검사 실패다. 오류 번호가 없거나 숫자가 아닌 응답도 연결·응답 실패로 취급한다. 없는 원격 번호를 만들지 않는다.

| 명령 | ADE와 같은 원본 | 출력과 경계 |
| --- | --- | --- |
| `fleet` | `useFleetAttention.ts`가 저장소마다 조회하는 `akra/kernel/fleet_attention` | 이미 실행 중인 저장소 하나의 `kernel`, `items`. 승인·작업·PR 등의 원인, 대상, 판과 다음 행동을 유지한다. 명령문·작업명·오류가 섞일 수 있는 `summary`와 `subject.issue.project_scope.workspace_dir`는 `[redacted]`로 바꾼다. 커널이 없으면 오류다. |
| `issue-handoff` | `githubProjects.ts`의 `akra/issue/handoffCopy` | **GitHub를 조회한다.** 지정한 저장소의 설정에 따른 push remote에서 대상 이름을 결정한다. 프로젝트 정책과 생성·게시 장부를 검사한 `sharedCopy.title`·`sharedCopy.body`만 반환한다. 승인 상태가 불명확하거나 기존 승인본과 다르면 인계하지 않는다. |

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
