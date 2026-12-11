# Rust 구조 검사 파싱 재사용

2026-12-11에 `822105f278d0eb2958ca47b6afc5788a994b701c`의 소스에서 구조
검사를 전후 비교했다. 금지 참조 검사는 파일을 한 번 파싱하고 같은 구문 트리를
crate 경로 검사와 테스트 블록을 제외한 문자열 검사에 사용한다. 규칙에 필요한 검사만
실행한다. 기존 시험에서 여러 줄에 걸친 crate 경로와 일반 문자열 패턴이 함께 검출되고,
주석과 리터럴 및 `cfg(test)` 블록의 참조가 제외되는지 확인했다.

WSL Linux x64에서 Rust 1.95.0과 기준 `Cargo.lock`이 고정한 `syn`, `quote`,
`proc-macro2`를 사용했다. `rustc --edition=2024 --test`로 구조 검사 실행 파일만
각각 만들었다. 두 실행 파일은 같은 소스 트리를 읽었다. `akra-ade` 제품 빌드는 0회였다.

| 측정 범위 | 기존 | 변경 | 실행 조건 |
| --- | ---: | ---: | --- |
| `issue_publish_goes_only_through_the_publish_intent_journal` | 9.733초, 8.911초 | 4.859초, 5.267초 | 한 스레드, AB·BA 각 한 쌍 |
| `architecture_boundaries` 152개 | 53.804초 | 46.636초 | 네 스레드, 48·48·48·8개씩 A/B 한 쌍 |

두 실행 파일의 시험 목록이 일치했다. 이름 목록을 줄바꿈으로 연결한 SHA-256은
`48f23309a078806bb766de0314148c0f1e2ab663286e886bc93e0a566d6bf01c`다.
각 묶음마다 통과한 이름을 선택 이름과 대조했다. 전후 모두 152개 통과, 실패 0개,
ignored 0개였다. 로컬 시험 구간에서 7.168초가 줄었다. GitHub 러너의 전체 CI 시간은
별도 표본으로 확인한다.
[기존 병합 후 구조 검사](https://github.com/RefinedStone/akra-desktop/actions/runs/48742925692/job/149839728551)
· [#2690](https://github.com/RefinedStone/akra-desktop/issues/2690)
· [#2911](https://github.com/RefinedStone/akra-desktop/issues/2911)
