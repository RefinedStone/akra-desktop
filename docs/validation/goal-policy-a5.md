# A5 · Goal 정책과 실행 경계 (#3802)

비교 기준: [dev 7a59d284b](https://github.com/RefinedStone/akra-desktop/tree/7a59d284b48f87be39944847a8d57748e3e8e5bc).
S0는 전체 실행기가 아니며 미사용 모델도 아니다. 아래는 저장소 내부의 호출 기준이다.

| 경로 | S0와 겹치는 규칙 | 보존할 차이와 실행 책임 |
| --- | --- | --- |
| [일반 검증](../../crates/services/src/application/service/goals/verify.rs) | 실제로 `verify_step → after_verification → next_action` 호출. 원래 작업과 관측의 바인딩·시각·revision을 대조하고 통과/미완료/실패/확인 불가를 판단한다. | 방·최근 요청·실행 완료·보류 여부는 서비스가 먼저 확인한다. S0의 완료는 **현재 단계**의 판단이지 목표 전체의 완료가 아니다. |
| [종료 확인 및 증거 재조회](../../crates/services/src/application/service/goals/verify.rs) | 확인된 종료 또는 완료 보고의 재검증은 위와 같은 통과→완료, 미완료→잔여 횟수 내 이어가기, 실패→허용 시 보완 규칙을 별도로 계산했다. 이 판단만 [단일 순수 함수](../../crates/domain/src/domain/goal_orchestration/policy.rs)로 통합한다. | 이미 종료를 확인한 경우 오래된 페이지 때문에 완료 증거를 버리지 않는다. **미완료 증거 재조회만으로는** 이 예외를 주지 않는다. 페이지 복구·원본 확인·남은 조건의 존재·예산 산정·다음 전송 직전 재검사는 단축하지 않는다. |
| [관측](../../crates/services/src/application/service/goals/advance.rs) · [회복](../../crates/domain/src/domain/goal/recovery.rs) | 불명 전송·정지·대상 불일치·재연결은 재전송의 근거가 아니다. | S0의 재관측/대기/사람 확인은 상태 변경 명령이 아니다. 서비스가 계정·방·scope·최근 요청·도구 종료를 확인하고 정지 요청과 그 관측을 구별한다. |
| [전송과 저장](../../crates/services/src/application/service/goals.rs) | S0는 의도·선점만 표현한다. | 실제 단계는 `reserve → save → submit_execution`. 전송 오류는 같은 키의 `Uncertain`을 별도로 저장한다. 이는 중복 저장이 아니라 선점과 불명 결과라는 **서로 다른 전이**다. 다음 tick은 기존 키부터 조회한다. |
| [S0 포트](../../crates/ports/src/application/port/outbound/goal_orchestration_port.rs) · [서비스 포트](../../crates/ports/src/application/port/outbound/goal_port.rs) | 전자는 계약 시험에 쓰이고 `ExecutionTarget`은 실제 방·목표·의도에서도 사용한다. | 저장소 내 실제 전송·관측은 `GoalExecutorPort`, 증거는 `GoalVerifierPort`, 영속화는 `GoalStorePort`. S0 포트로 이중 실행하지 않는다. 새 포트나 원장을 만들지 않는다. |

## 대조 방법

[합성 시험](../../crates/services/src/application/service/goals/tests/acceptance/policy_contract.rs)에서 같은 요청의 바인딩과 가짜 관측으로 순수 결과와 실제 `GoalService::tick`의 결과를 각각 확인한다. 실제 계정·도구·모델 없이 메모리 저장소와 가짜 실행기만 쓴다. A6의 [공통 fixture](../../tests/fixtures/goal_contract_v1.json)에서 사례 키를 읽으며, 불명 전송을 재조회한 뒤 공개 차단 상태가 Desktop과 일치하는지도 확인한다.

| 사례 | S0 | 서비스에서 확인할 결과 |
| --- | --- | --- |
| normal | Complete | 현재 단계만 한 번 완료, 체크포인트 한 건 |
| deliveryUnknown | Reobserve(DispatchUnknown) | Uncertain, 같은 활성 키 유지, 재시작 후 중복 전송 없음 |
| stopped | AskUser(Stopped) | 중지 확인 후 Stopped, 완료 처리 없음 |
| invalidScope | AskUser(IdentityMismatch) | 다른 작업 폴더의 완료 보고를 거부하고 Uncertain 유지 |
| reconnected | Wait | 끊긴 페이지가 돌아와도 원래 요청을 계속 관측, 새 전송 없음 |

[A0의 AST 경계](../../tests/architecture_boundaries.rs)가 S0와 서비스·실제 포트를 함께 검사한다. 별도 crate로 옮기지 않는다. 순수 규칙과 소비자는 있지만 A1·#2911의 변경 범위/빌드 개선 근거가 없고 외부 실행·저장은 여전히 기존 서비스 몫이다. 회귀 시 이 조각만 되돌리면 된다. 저장 형식·공개 DTO·실행기·시험 위치는 바꾸지 않는다.
