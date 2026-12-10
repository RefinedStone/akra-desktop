# G8 체리픽 경로 비교

2026-12-11 기준으로 기존 Git 적용 경로를 유지한다. 후보가 ref만 바꾸면 체크아웃된 인덱스가
이전 상태에 머문다. 미리보기의 tree를 재사용한 후보는 WSL에서 적용 구간을 약 11 ms 줄였고,
Windows에서는 약 97 ms 늘렸다. [이슈 #3485](https://github.com/RefinedStone/akra-desktop/issues/3485)

## 검증 범위

[비교 스크립트](artifacts/git-graph-g8-3485/compare.py)는 임시 저장소에 공통 base,
서로 갈라진 두 브랜치, 충돌 없는 커밋 12개, 빈 커밋, 충돌과 후속 커밋을 만든다.
같은 OS에서 같은 커밋 집합을 두 경로에 적용한다. 시스템과 사용자 Git 설정을 비활성화한다.

미리보기 비교는 [현재 구현](../../src/adapter/outbound/git/workspace/cherry_pick.rs)의
topological 순서, `git cherry`, `merge-tree` 분류를 재현한다. 기존 적용 비교는
[`pick_one`](../../src/adapter/outbound/git/workspace.rs)의 Git 명령으로 커밋을 하나씩 적용한다.
후보 비교는 `commit-tree`로 객체를 만든 뒤 예상 이전 SHA를 명시해 `update-ref`를 한 번 호출한다.
스크립트는 Git 명령을 직접 호출하므로 Akra 앱이나 Rust 작업 일지의 실행 시간은 측정에서 빠진다.

| 상황 | 확인 결과 |
| --- | --- |
| 깨끗한 12개 커밋 | 각 OS에서 두 경로의 최종 커밋 SHA, tree SHA, 커밋 제목과 순서가 일치했다. |
| 중복·원래 비어 있던 커밋 | 기존 미리보기 규칙은 둘을 이미 적용됨으로 분류한다. 기존 서비스는 그 분류를 적용 전 제외한다. Git에 둘을 직접 넘기면 각각 중지한다. |
| 한 커밋 적용 뒤 충돌 | Git은 적용한 커밋에서 멈추고 `CHERRY_PICK_HEAD`와 충돌 경로를 남긴다. `cherry-pick --abort` 후 `reset --keep`으로 그룹 시작점과 깨끗한 상태를 복원했다. 후보는 같은 경로에서 멈추고 ref와 인덱스를 그대로 뒀다. 둘 다 후속 커밋을 적용하지 않았다. |
| 기준 ref 이동 | 예상 이전 SHA로 ref 갱신을 시도하니 Git이 요청을 거부했고 이동한 ref를 보존했다. |
| 체크아웃된 ref 갱신 | ref 갱신은 성공했다. 새 `HEAD`와 이전 인덱스 사이에 차이가 생겼다. |

현재 [서비스](../../src/application/service/git_operation/sequence_start.rs)는 보호 규칙과
작업 일지를 사용해 시작 위치와 각 커밋을 확인한다. 이 경로를 유지하면 기준 ref가 움직였을 때의
중단, 충돌 일시정지, 그룹 복구 계약을 계속 쓸 수 있다. G8 후보는 제품에 연결하지 않는다.

## 시간

동일 호스트에서 각 구간을 7회 실행했다. 중앙값이며 단위는 ms다. 순서를 교대로 바꾸고
각 측정 전에 같은 기준 커밋으로 복원했다. 후보 시간에는 체크아웃된 인덱스와 작업 트리를
맞추는 비용이 포함되지 않는다.

| 환경 | 미리보기 | 기존 Git 적용 | 후보 적용, tree 재계산 | 후보 적용, 미리보기 tree 재사용 |
| --- | ---: | ---: | ---: | ---: |
| Windows, Git 2.53.0.windows.1 | 868.3 | 332.2 | 850.0 | 428.9 |
| WSL Ubuntu, Git 2.43.0 | 57.8 | 39.8 | 55.5 | 28.6 |

저장소 루트에서 Python 3와 Git 2.43 이상으로 실행한다.

```powershell
py -3 docs/validation/artifacts/git-graph-g8-3485/compare.py
```

```sh
python3 docs/validation/artifacts/git-graph-g8-3485/compare.py
```
