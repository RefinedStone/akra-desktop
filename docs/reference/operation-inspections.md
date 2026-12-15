# 운영 상태만 조회하기 (#3723)

```sh
akra kernel inspect fleet --workspace .
akra kernel inspect issue-handoff --workspace . --number 42
```

두 명령은 같은 OS 사용자의 **이미 실행 중인 로컬 Gateway**에 요청 하나를 보낸다.
Gateway가 없다고 자동으로 시작하거나 저장소 커널에 새 클라이언트를 붙이지 않는다.
기본 출력은 JSON이고, 앞이나 뒤에 `--human`을 붙이면 읽기용이다. 명세는
`akra describe`의 `cli_output.inspections`에 있다. 종료 코드 0은 조회 성공이지 작업 완료가 아니다.
실패 시 종료 코드 1이다. 빈 목록으로 바꾸거나 Gateway의 오류 원문을 내보내지 않는다.

| 명령 | ADE와 같은 원본 | 출력과 경계 |
| --- | --- | --- |
| `fleet` | `useFleetAttention.ts`가 저장소마다 조회하는 `akra/kernel/fleet_attention` | 이미 실행 중인 저장소 하나의 `kernel`, `items`. 승인·작업·PR 등의 원인, 대상, 판과 다음 행동을 유지한다. 명령문·작업명·오류가 섞일 수 있는 `summary`는 `[redacted]`로 바꾼다. 커널이 없으면 오류다. |
| `issue-handoff` | `githubProjects.ts`의 `akra/issue/handoffCopy` | **GitHub를 조회한다.** 지정한 저장소의 설정에 따른 push remote에서 대상 이름을 결정한다. 프로젝트 정책과 생성·게시 장부를 검사한 `sharedCopy.title`·`sharedCopy.body`만 반환한다. 승인 상태가 불명확하거나 기존 승인본과 다르면 인계하지 않는다. |

`fleet`은 여러 경로를 자동 탐색하지 않는다. 필요한 저장소마다 호출하고 오류를 따로 표시한다.
`issue-handoff`는 프로젝트가 다른 이슈를 임의로 지정할 수 없고 `-c` 설정 덮어쓰기도 받지 않는다.
이 조회는 원격 게시나 AI 전송 요청이 아니다. Gateway는 인계 중 기존 서비스의 저장소 범위와
게시 잠금을 사용한다. 공유본도 외부에 전송하기 전 내용을 확인한다. 두 명령은 원문 로그·Vault
복호화·승인·검증 취소·머지를 제공하지 않는다.

## 격리 검증

`cargo test --locked --test operations_cli`는 임시 Git·프로필에서 공개 실행 파일을 호출한다.

- 실제 로컬 저장소: 계획 생성 재시도 시 동일 접수 ID와 작업 하나, 키 충돌 거절, 접수 이력과
  단건 조회 일치, 이슈·위임·PR 결과 읽기, 실행 중인 커널이 없을 때의 거부.
- 가짜 Gateway: 실제 로컬 IPC에서 요청 메서드·인자·횟수 확인, 다른 remote 선택, 재접속,
  비정상 응답과 오류에서 원문 제외. GitHub·실계정·모델을 호출하지 않는다.
- 실제 인계 서비스의 마스킹·게시 승인 검사와 실행 중인 커널만 조회하는 규칙은 별도 계약 시험이다.
  CLI와 실계정을 연결한 인수 결과로 해석하지 않는다.
