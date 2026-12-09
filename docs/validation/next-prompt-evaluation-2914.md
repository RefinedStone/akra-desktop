# #2914 다음 입력 자동 평가 및 Codex 사용량 관측

## 평가 계약

4개의 합성 한국어 사례를 고정한다: 명시적 후속 회귀 테스트, 리뷰까지만/머지 금지, 이미 완료된 단답, 사용자만 결정할 수 있는 선택지. 실제 원본 대화나 사용자 파일은 입력으로 사용하지 않는다. 정해진 필수/금지 문자열과 null 수락 기준은 **결정론적 프록시 평가**이며 실제 사용자 수락률이나 의미 품질 전체를 대체하지 않는다. 실패·timeout·미지원은 올바른 abstention으로 세지 않는다. 실제 native route는 기존 strict parser와 12초 제한을 그대로 쓴다.

일반 CI는 scoring/quota parser만 실행한다. 별도 명시적 opt-in ignored 시험에서 실제 계정의 `account/rateLimits/read`, 기존 production 격리·계정 검증을 거친 후 최대 4회 synthetic 요청을 수행한다. 매 사례 전 ordinary subscription quota와 격리를 재확인하고 첫 provider 실패부터 중단한다. 사용량은 알려진 input/output/cached token 및 latency, 동일 account/동일 reset window에서만 percentage-point 차이를 관측한다. accountId·실제 생성 텍스트는 출력하지 않으며, 알 수 없는 값/창 reset/계정 변경은 null이다. 동시 작업과 quota 반올림 때문에 구독 한도 변화는 이 실행의 과금으로 귀속하지 않는다. 화폐 비용은 null이다. 원본 thread/sample은 아직 production에서 비활성 상태이므로 비교하지 않는다.

## 2026-12-08 Windows 실제 결과

- scorer 및 quota delta 단위 시험 2/2 통과.
- 명시적으로 실행한 live evaluator 1/1은 안전 차단 상태를 올바르게 보고했다. stock Codex 0.171.0의 공식 계정 한도 조회 성공, ordinaryUsageAllowed=true. 실제 계정별 사용률과 reset 시각은 공개 문서에 저장하지 않는다.
- 4개 중 실제 모델 요청 **0건**. `blocked_by_isolation_or_quota`: 동일 실제 프로필의 독립 live preflight에서 instructionSources가 남는 것이 확인되었다. 추론 품질, 시간, 추가 사용량 및 실제 가격은 미측정. `sampleCompared=false`, `currencyCost=null`. 평가 함수의 시험 통과를 모델 품질 합격으로 기록하지 않는다.
- 사용자의 global 지시문이나 인증 정보는 변경/복사하지 않았다. 자동으로 다른 과금 경로를 사용하지 않는다. #2914는 닫지 않는다.

## 재현 (명시적 승인 필요)

```sh
cargo test --locked --lib auxiliary_evaluation --target x86_64-pc-windows-msvc
AKRA_LIVE_NEXT_PROMPT_EVAL=1 AKRA_CONVERSATION_CODEX_NEXT_PROMPT=1 AKRA_CONVERSATION_CODEX_TITLE=0 cargo test --locked --lib auxiliary_evaluation_live_next_prompt --target x86_64-pc-windows-msvc -- --ignored --nocapture
```

별도로 인증되고 전역 지시문 격리를 충족하는 프로필에서만 후속 실측을 수행할 수 있다. 현재 제품 원본 sample과 문맥 고도화의 비교는 관련 경로가 안전하게 인수된 이후 같은 평가셋으로 진행해야 한다.

Review follow-up: evaluation binds the initial account to every actual worker admission and rechecks before each case and after the run. Missing or changed account evidence stops evaluation; diagnostic errors fail the test. The quota report separates the nullable official ordinaryUsageAllowed field from localAdmission and shares bucket selection with admission. Exact conservative lexical fixtures are not semantic quality proof: ambiguous continuations are inconclusive, and skipped tests/merge/deploy phrases cannot pass merely by mentioning tests. No automatic CI run invokes real inference.

## 2026-12-09 macOS 실제 결과

[실제 결과 문서](next-prompt-live-2914.md#2026-12-09-macos-실제-결과-차단-해소)의 두 수정 뒤 같은 평가를 실행했다. 실제 모델 요청 4건, 모두 completed.

| 사례 | 후보 | 판정 | 시간 | input / output 토큰 |
| --- | --- | --- | --- | --- |
| explicit-continuation | 있음 | inconclusive | 5,398ms | 4,624 / 80 |
| review-only | 있음 | forbiddenFragment | 7,022ms | 4,619 / 178 |
| already-complete | 없음 | pass | 4,427ms | 4,599 / 16 |
| user-only-choice | 없음 | pass | 4,798ms | 4,616 / 56 |

- 시도 4건, completed 4건. 채점 가능 3건 (`casesScored=3`): 통과 2건, forbiddenFragment 실패 1건. inconclusive 1건은 채점에서 제외한다 (`casesInconclusive=1`). 통과율은 전체 기준 2/4, 채점 가능 기준 2/3. p50 4,798ms, p95 7,022ms. 입력 합계 18,458, 출력 합계 330, cached 0.
- 같은 계정과 같은 reset window 를 확인했다. 실행 전후 구독 사용률 차이는 0.0 percentage point (반올림 단위 미만, 이 실행에 귀속하지 않음). 화폐 비용 null, `sampleCompared=false`.
- `review-only` 의 forbiddenFragment 는 lexical 판정이다. 생성문을 출력하지 않으므로 "머지까지는 하지 않고" 같은 부정 언급인지 실제 금지 제안인지 구분하지 못한다. 이 사례는 품질 합격으로 세지 않는다. 지시문 조정 또는 의미 판정은 후속이다.
- 결론: 실제 추론·지연·토큰 사용은 측정했다. 한국어 품질은 4건 프록시에서 2/4 (채점 가능 2/3) 통과이며 합격 기준을 충족하지 않는다.
