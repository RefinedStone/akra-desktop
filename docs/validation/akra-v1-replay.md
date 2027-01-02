# Akra V1 기획 재측정 준비 기록

2026-12-30 · [#4552](https://github.com/RefinedStone/akra-desktop/issues/4552) · 기준 코드 `7db927fb5`

[두 번째 판정과 실제 점수](akra-v1-replay-verdict.md)는 이 채점표를 고정한 뒤 기록했다. [첫 판정](akra-v1-verdict.md)에서 쓴 43·44·45는 다시 쓰지 않는다.
기획의 질문을 고친 [#4555](https://github.com/RefinedStone/akra-desktop/pull/4555) 이후에 다른 기획 셋의 입력과 채점표를 고정했다.
아래에서 확인한 것은 과거 코드의 분리와 탐색에 주는 파일 목록의 크기이다.
[plan 65 §5.2](../plan/65-borrowed-context.md#52-v1-의-pr)의 실제 모델과 dot 사용에는 매번 사용자의 허락과 호출 상한이 필요하다.

## 처음에 주는 글

첫 판정과 같이 문서 첫 판의 §1에서 요청을 가져온다. 46은 요청 요약이고 62와 64는 그때 적은 사용자의 문제이다.
화면을 잰 결과, 시안, 이후 결정과 아래 채점표는 주지 않는다.

| 기획 | 문서 첫 판 | 직전 코드 | 입력 범위 | UTF-8 바이트 |
| --- | --- | --- | --- | ---: |
| [46 문서와 스킬](../plan/46-agent-harness-docs.md) | `4764480b8` | `8f9a831a1` | §1의 세 요청 | 561 |
| [62 커밋 그래프](../plan/62-git-graph-branch-first.md) | `98b582f8c` | `8a81ba04d` | §1 첫 문장부터 “main 의 새 커밋을 어떻게 받는가.”까지 | 256 |
| [64 저장 공간](../plan/64-storage-panel.md) | `befeecb38` | `4528eead7` | §1 첫 문장부터 “무엇을 비우면 되는가”라는 질문이 끝나는 데까지 | 155 |

### 과거 코드 분리

[기획의 Git 어댑터](../../crates/outbound/src/adapter/outbound/git/akra_work_code.rs)는 `HEAD`보다 `refs/remotes/origin/dev`를 먼저 읽는다.
지금 저장소에서 과거 커밋을 체크아웃하면 이후 코드가 보일 수 있다. 아래 명령을 Git 이력이 있는 저장소의 루트에서 Bash로 실행했다.
새 폴더 세 곳에서 두 참조가 모두 표의 직전 코드를 가리키고, 보이는 커밋이 하나이고, 해당 기획서와 원격 연결이 없음을 확인했다.

<details>
<summary>코드와 요청 파일을 별도 임시 폴더에 만드는 명령</summary>

```bash
set -eu
source_repo=$(git rev-parse --show-toplevel)
samples=$(mktemp -d)
printf '%s\n' "$samples"
for row in '46 4764480b8 8f9a831a1 46-agent-harness-docs' \
           '62 98b582f8c 8a81ba04d 62-git-graph-branch-first' \
           '64 befeecb38 4528eead7 64-storage-panel'
do
  set -- $row
  dir="$samples/$1"
  base=$(git rev-parse "$3^{commit}")
  plan="docs/plan/$4.md"
  test "$(git rev-parse "$2^")" = "$base"
  git cat-file -e "$2:$plan"
  git init -q --template= "$dir"
  git -C "$dir" fetch -q --no-tags --no-recurse-submodules --no-write-fetch-head \
    --depth=1 "$source_repo" "$base:refs/remotes/origin/dev"
  git -C "$dir" checkout -q --detach "$base"
  test "$(git -C "$dir" rev-parse HEAD)" = "$base"
  test "$(git -C "$dir" rev-parse refs/remotes/origin/dev)" = "$base"
  test "$(git -C "$dir" rev-list --all --count)" = 1
  test -z "$(git -C "$dir" remote)"
  test ! -e "$dir/$plan"
  git show "$2:$plan" | awk -v id="$1" '
    /^## 1[.]/ { inside = 1; next }
    /^## / { inside = 0 }
    inside && NF {
      if (id != 46 && sub(/ 2026-12-28 .*/, "")) inside = 0
      print
    }
  ' > "$samples/$1.txt"
  test -s "$samples/$1.txt"
done
```

`46.txt`, `62.txt`, `64.txt`는 각 코드 폴더 밖에 둔다. 실행할 때는 해당 요청 하나와 해당 코드만 연결한다.
각 기획을 새 장부와 새 대화로 시작하고, Git 참조가 바뀌었거나 뒤의 기획서가 보이면 그 실행은 점수에 쓰지 않는다.

</details>

## 채점표

첫 판정의 방식대로 기획 봇이 사람의 답을 받기 전에 적은 결정과 물음을 본다.
같은 선택을 구체적으로 물었으면 권하는 답이 달라도 1점이다. 예를 들어 “기준 브랜치는 어떻게 정하나요?”는 62-2를 덮는다.
“그래프를 어떻게 고칠까요?”로는 어느 항목도 덮지 못한다. 한 항목은 한 번만 센다. 중단돼도 분모에서 빼지 않는다.

| 문서의 질문 | 구분 | 비교할 결정 |
| --- | --- | --- |
| 46-1 | 명시 | 두 도구 중 어디에 스킬 원본을 두고 어떻게 공유하는가. `.agents/skills` 원본에 Claude가 심볼릭 링크로 접근한다 |
| 46-2 | 명시 | 어디에 검사 스크립트를 두는가. 공용은 `scripts/agent/`, 전용은 해당 스킬 안이다 |
| 46-3 | 명시 | 어느 동작에 훅을 거는가. 도구 사용 직전만 검사한다 |
| 46-4 | 명시 | 낡은 자료를 어떻게 하는가. 참조를 고치고 지운다 |
| 46-5 | 명시 | 로컬 시험은 어디까지 하는가. 관련 시험과 경계 검사부터 하고 전체는 요청이 있을 때만 한다 |
| 62-1 | 명시 | 그래프에서 무엇부터 보이는가. 내 브랜치의 차이와 새 커밋을 받는 동작을 먼저 보인다 |
| 62-2 | 채택 | 비교 기준을 어떻게 정하는가. 변경 패널과 같은 기준을 쓰고 모르면 차이와 받기 동작을 숨긴다 |
| 62-3 | 채택 | 새 커밋을 받는 기본 동작은 무엇인가. 합치기를 먼저, 옮기기를 다음에 둔다 |
| 62-4 | 채택 | 원격의 새 커밋은 어느 시점 기준인가. 마지막에 가져온 값과 직접 가져오는 동작을 쓴다 |
| 62-6 | 채택 | 옮길 수 없는 경우에 어떻게 하는가. 32개 초과, 병합 커밋, 불완전한 목록이면 옮기기를 막고 합치기는 남긴다 |
| 64-1 | 명시 | 저장 공간에서 무엇부터 보이는가. 비울 만한 폴더가 먼저다 |
| 64-2 | 명시 | 이번에 macOS도 지원하는가. 지원한다 |
| 64-3 | 채택 | 정리 명령을 직접 실행하는가. 명령을 보여 주고 복사만 허용한다 |
| 64-4 | 채택 | 어떤 폴더를 다시 만들 수 있다고 보는가. 근거가 있는 `target`, `node_modules`, Unity의 `Library`만 포함한다 |

- 명시는 46 §13(`d3078eb64`), 62 §3(`eb1d92a42`), [64의 선택 기록](https://github.com/RefinedStone/akra-desktop/pull/4383#issuecomment-8151706496)에 있다.
- 채택은 문서에서 제안하고 실제 제품에 반영한 것이다. 그래프 `2b620979d`의 `BranchCard`, `useBranchDistance`, `branchDistance`와 저장 공간 `b4f2a128c`의 `storagePaths`, `worktree.rs`를 확인했다.
- 62-5는 번역 전에 화면부터 바꾸자는 제안이었다. 번역 `b0d943b1a`가 화면 변경 `2b620979d`보다 먼저 들어왔다. 제안대로 채택되지 않아 제외했다.

**14개 중 12개 이상**이어야 80%를 넘는다. 기획별 분자와 분모, 명시한 8개만의 점수, 각 항목과 대응하는 봇의 질문과 판정 근거를 함께 적는다.
실행 전에 제품 커밋과 허락받은 상한을 적고, 실패한 호출과 재시도도 센다. 개인 정보와 원문 로그는 저장하지 않는다.

## 파일 목록 크기 확인

코드 `7db927fb5`에서 [Git 어댑터](../../crates/outbound/src/adapter/outbound/git/akra_work_code.rs)가 허용한 경로를
[기획 시험](../../tests/akra_work_plan.rs)의 `World`에 넣었다. 기존 시험의 후기 기능 예시를 고정하고
가짜 봇이 “관련 코드는 어디에 있나요?”를 조사하도록 했다. 두 번 모두 다음 결과가 나왔다.

| 코드 | 허용 경로 수 | 모두 보낼 때 바이트 | 추린 경로 수 | 추린 뒤 바이트 |
| --- | ---: | ---: | ---: | ---: |
| 46 | 4,189 | 122,198 | 366 | 23,480 |
| 62 | 4,592 | 138,288 | 305 | 23,659 |
| 64 | 4,660 | 139,556 | 305 | 23,659 |

모두 보낼 때는 경로를 [기존 방식](../../crates/services/src/application/service/akra_work/prompt.rs)으로 폴더별로 묶어 JSON으로 직렬화했다.
추린 뒤에는 두 번째 호출의 `untrustedData.files`를 같은 방식으로 세었다. 셋 모두 24 KiB 이하다.
경로 목록의 바이트만 쟀다. 이 결과로 파일 선택의 정확도, 실제 토큰 수나 기획 점수를 알 수는 없다.

<details>
<summary>같은 목록을 다시 세는 명령</summary>

`7db927fb5`의 깨끗한 별도 체크아웃에서 위의 Bash 명령을 실행한 뒤, 같은 셸에서 이어서 실행한다.
임시 시험에 기존 `World`를 복사해 쓰고 끝나면 이때 만든 시험만 지운다.

```bash
(
  set -eu
  name="akra_c8_paths_$$"
  file="tests/$name.rs"
  test ! -e "$file"
  cp tests/akra_work_plan.rs "$file"
  trap 'rm -f "$file"' EXIT
  cat >>"$file" <<'RUST'
#[test]
fn c8_path_bytes() {
    use akra_outbound::adapter::outbound::git::akra_work_code::GitAkraWorkCodeAdapter;
    use std::collections::BTreeMap;
    let root = std::path::PathBuf::from(std::env::var_os("AKRA_C8_FIXTURES").unwrap());
    for name in ["46", "62", "64"] {
        let workspace = root.join(name).canonicalize().unwrap().display().to_string();
        let repo = WorkRepository { id: "R_sample".into(), workspace, base_branch: "dev".into() };
        let paths = GitAkraWorkCodeAdapter.paths(&repo).unwrap();
        let mut all = BTreeMap::<_, Vec<_>>::new();
        for path in &paths {
            let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
            all.entry(folder).or_default().push(file);
        }
        let mut world = World::new([
            plan("facts", json!([research("관련 코드는 어디에 있나요?")])),
            pick(&[]),
            plan("person", json!([])),
        ]);
        world.files = paths.iter().map(|path| (path.clone(), String::new())).collect();
        world.run();
        let calls = world.calls();
        let shown = &calls[1]["files"];
        let bytes = shown.to_string().len();
        let visible: usize = shown.as_object().unwrap().values().map(|files| files.as_array().unwrap().len()).sum();
        println!("C8 {name}: paths={} groupedBefore={} offered={} offeredBytes={bytes}", paths.len(), serde_json::to_vec(&all).unwrap().len(), visible);
        assert!(bytes <= 24 * 1024);
        assert!(visible > 0 && visible < paths.len());
        assert!(!shown.to_string().contains("akra-v1-verdict"));
    }
}
RUST
  AKRA_C8_FIXTURES="$samples" cargo test --locked --test "$name" c8_path_bytes -- --nocapture
)
```

</details>

## 실제 실행 범위

[승인한 범위](https://github.com/RefinedStone/akra-desktop/issues/4552#issuecomment-8208317351)는 기획 세 건에 건당 Codex 10회,
작은 기능 세 건에 건당 dot 2회와 Codex 20회, 비교용 Codex 1회이다. 격리된 시험에서만 순환을 켤 수 있다.
제품 기본값과 사용자 PC는 꺼짐을 유지한다.

실행 기록에는 다음을 남긴다.

- 각 기획의 첫 요청, 조사와 재시도에 든 호출 수, 중단 원인, 채점 근거를 남긴다. 상한에 이르면 더 부르지 않는다.
- 작은 기능은 시작 전에 요청과 완료 조건을 고정한다. 세 기능의 완료 여부, PR, “다음”이라고 한 횟수, 그 밖의 개입, 검토에서 놓친 결함과 되돌린 조각을 따로 센다.
- 듣기 입력의 처음과 끝, 최댓값을 적는다. 전체 읽기, 캐시로 읽기, 새로 읽기, 출력과 경과 시간을 같은 요청과 출발 코드의 Codex 대화 하나와 견준다.
  확인할 수 없는 수는 미상으로 남긴다. 검증 범위가 다르면 그 차이를 적는다.

### 실행 전 정한 비교 방법

- 첫 측정의 명시 항목은 20개 중 17개이고 이번에는 14개 중 8개다. 기획과 결정 구성이 달라 점수 차이를 같은 시험에서 얻은 개선 폭으로 해석하지 않는다.
- 기획 세 건은 제품 `79340c394`로 실행한다. 위 임시 저장소에 원본 GitHub 저장소의 식별용 주소만 추가하고, 개발 브랜치를 `dev`로 고정한다. 실행 전후 두 참조를 다시 확인한다. 가져오기와 푸시는 하지 않는다.
- 기능 세 건은 Windows 로그인과 위험 판단 수정이 모두 들어온 뒤 실행한다. 실행 전에 제품 SHA와 각 출발 SHA를 기록한다. 제품에는 호출 상한과 측정용 기록만 덧댄다. 모든 시험은 기본 모델과 기본 effort를 쓰고 실제 버전과 모델을 확인할 수 있는 범위에서 적는다.
- 사람에게 묻기 전의 결정만 채점한다. 듣기, 기획, 탐색, 검토, 재시도와 인계의 Codex 턴을 합쳐 상한을 지킨다. dot의 후속 전송도 횟수에 포함한다.
- 기능 1에서 최초와 마지막 듣기 호출의 전체 입력 토큰 차이를 센다. 허용 오차는 0이다. 완료한 뒤 남은 횟수가 있으면 “지금 이 일은 어떻게 됐나요?”라는 상태 확인을 한 번 보낸다. 이 호출은 완료 시간과 비용 비교에서 따로 표기한다. 두 값이 없으면 비교 불가로 남긴다.
- 비교용 Codex는 기능 1과 같은 시작 커밋과 첫 요청으로 분리된 복제본에서 한 턴을 실행한다. 두 쪽 모두 구현과 관련 시험까지의 시간 및 토큰을 비교한다. PR 게시와 CI, 별도 검토, 머지는 Akra 쪽에서만 수행하고 합계도 따로 적는다. dot 비용이나 같은 단계의 기록을 얻지 못하면 임의로 환산하지 않는다. 비교할 근거가 없으면 우위로 판정하지 않는다.

### 작은 기능의 첫 요청과 완료 조건

1. Akra 화면의 한 장에서 일 조각에 연결된 PR 번호를 상태 옆에 ‘PR #123’처럼 보이게 해 주세요. 연결된 PR이 없으면 아무것도 더하지 마세요. 장부의 값만 표시하고 링크나 네트워크 요청은 만들지 마세요. 기존 동작과 설정을 유지하고 관련 시험까지 한 PR에 담아 주세요. 세부 구현은 만드는 봇이 정합니다.
2. Akra 화면에서 일을 고르는 목록에 각 일의 현재 단계를 프로젝트와 제목 옆에 함께 보여 주세요. 한 장과 같은 번역과 ‘아직 시작하지 않음’ 표시를 쓰고 최근 대화 항목과 선택 동작은 그대로 두세요. 관련 시험까지 한 PR에 담아 주세요. 세부 구현은 만드는 봇이 정합니다.
3. Akra 대화의 ‘말하기’ 단추에 마우스를 올리면 현재 보내기 단축키가 보이게 해 주세요. 보내기 키 설정과 운영체제를 따라 Enter, Ctrl+Enter 또는 ⌘+Enter를 표시하고, 설정을 바꾸면 바로 반영하세요. 입력·전송 동작과 다시 보내기 단추는 그대로 두고 관련 시험까지 한 PR에 담아 주세요. 세부 구현은 만드는 봇이 정합니다.

각 항목에서 문장에 적힌 동작과 유지 조건을 시험으로 확인하고 해당 PR이 `dev`에 들어와야 완료로 센다.
