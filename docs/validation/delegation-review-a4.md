# PR 리뷰 위임 경계와 회귀 검증 (#3801)

비교 기준: dev `7a59d284b`. Gateway가 리뷰 입력을 갖는 것은 아니다. 두 진입점은 같은
전이 규칙과 저장 포트를 사용하고, **같은 작업의 전송은 장부의 조건부 갱신에 성공한 한 주체만** 한다.
조율기는 상태나 작업 큐를 따로 보유하지 않는다.

| 진입점 | 유지하는 책임 | 응용 계층이 맡는 일 |
| --- | --- | --- |
| Gateway `Delegations::reconcile_workspace` | 연결·승인, 실제 계정 조회, 수명 잠금, 워커와 RPC | `DelegationReconcilePort` → `DelegationCoordinator::advance`. 선택한 대화의 원계정 확인, 후보 선택, 관찰·결산. 격리된 모델 리뷰는 만료·중단 정리만 가능하다. |
| 독립 watcher `RoutedPrReview` | 저장소 검증, 정책·장부·모델 포트·시계와 실행 환경 조립 | 같은 PR의 취소된 리비전 확인 → 기존 기한 만료 건 정리 → 멱등 제출 → 반환된 작업 ID만 같은 `advance`로 전진 → 기존 상태에 맞는 `ReviewProgress` 반환. Gateway나 브라우저 드라이버를 만들지 않는다. |

- `pr_review:` 뒤에 소문자 저장소명, PR 번호, HEAD를 콜론으로 이어 만든 문자열의 SHA-256을 붙인다.
  PR 본문·인증 정보는 키나 작업 지시문에 넣지 않는다.
- 기존 `next_action`, `select_backend`, `can_fall_back` 및 SQLite의 예산·동시성·조건부 갱신이 기준이다.
  전송 후 응답 유실은 재전송 근거가 아니다. 진행 중 취소된 모델 예약은 응답 폐기 또는 기한 만료로 정리한다.
- 게시 동의와 댓글 예약은 계속 `PrReviewService`와 기존 리뷰 저널이 소유한다.
  새 테이블, 스키마, backend, 승인 권한, 외부 작업은 없다.

## 재현과 판정

```sh
cargo test --locked --all-features --lib -- delegation::tests pr_review::tests tests::delegation_ sqlite_delegation_store::tests gateway::lifecycle::tests
node scripts/agent-plan.mjs --run
```

합성 모델·시계와 격리된 임시 SQLite 장부로 다음을 확인한다.

- 계정이 바뀌면 재조회해도 승인 대기 그대로이고 추가 전송은 0회.
- Gateway 틱은 watcher의 대기 작업을 전송하지 않고 기한 도달 때만 만료 처리.
- 동일 리비전 모델 응답 유실 후 재시작·장부 유실까지 총 1회 호출. 사라진 장부는 만들지 않는다.
- 새 작업의 예산 검사 전에 만료 처리. 다른 작업과 다른 PR은 건드리지 않는다.
- 취소·만료와 응답이 경합하면 늦은 결과를 보관하지 않는다.
- 모델 호출 도중 watcher를 잃어도 재시작 시 Pending을 유지한다. 취소 후 남은 중단 예약은 기한 전에는 보류한다.
- 같은 저장소·PR의 취소된 리비전만 취소하고, 다른 호출자·저장소·PR·최신 리비전은 유지한다.

`6110e88ea`부터 `active()`는 읽기 전용이다. 기존 두 loopback 시험은 입력에 장부가 필요하므로
시험이 직접 만든 새 빈 디렉터리에서만 미리 초기화한다. 실제 watcher에서 장부가 없거나 읽기에 실패하면
그 상태를 신규 작업공간으로 간주하지 않고 전송을 막는다. 최초 설치 여부를 판별하는 별도 정책은 이 변경의 범위 밖이다.

## 단일 전환과 원복

별도 shadow 실행이나 이중 기록은 하지 않는다. 비교는 실계정 호출이 아닌 고정 fixture 결과로 한다.

- Gateway 이상: 해당 워커를 중단하고 이전 빌드의 `Delegations::advance`로 되돌린 뒤 같은 장부로 재개한다.
- watcher 이상: 해당 watcher를 중단하고 이전 빌드의 `expire_pr_reviews` / `advance_pr_review` 경로로 되돌린다.
  이전 watcher는 두 helper가 있는 같은 버전의 Gateway 모듈과 함께 빌드해야 한다.
- 두 진입점이 같은 프로세스에 있으면 이 PR 전체를 함께 되돌린다. 전송 중인 기존 프로세스와
  되돌린 프로세스를 겹쳐 실행하지 않는다. DB 초기화, 키 재발급, 전송 결과 불명 작업의 수동 재제출은 원복 절차가 아니다.
