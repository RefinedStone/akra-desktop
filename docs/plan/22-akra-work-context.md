# 22. 작업 컨텍스트 (work context)

상태: **부분 구현**. 1단계 완료 (스레드의 외부 문서 수집과 Desktop 목록) · 기준일: 2026-11-11 ·
관련: plan 18(kernel 프로토콜), plan 20(observe-and-offer), plan 21(MCP hub)

## 한 줄 요약

Akra 가 스레드, 작업, 프로젝트에 관련된 외부 문서(Notion, Jira, GitHub 등)를 **모델 없이 코드로** 수집해 장부에
적는다. AI 에게는 지금 하는 일과 맞는 문서만, 필요한 만큼만 준다. 수집, 변경 확인, 표시는 모델 토큰을 쓰지 않는다.

## 왜 필요한가

- Codex 앱은 세션마다 AI 가 도구로 관련 문서를 다시 찾고 전체를 다시 읽는다. 찾는 턴과 읽는 토큰이 매번 든다.
- Akra 에는 저장소별 kernel, planning 작업, 브랜치와 PR, 상주 Gateway 가 있다. 관계를 저장하고 이어 쓸 수 있다.
- 이 문서는 처음의 "스레드 연결(thread binding)" 안을 대신한다. 사람이 문서를 직접 묶는 대신, Akra 가 흔적에서
  관계를 찾는다. 사람의 고정과 제외는 자동 판단을 고치는 선택 기능이다.

## 원칙

1. **수집은 코드가 한다.** 주소와 키는 정확히 읽을 수 있는 흔적(메시지, 명령, 도구 인자, 브랜치, 커밋, PR)에서 뽑는다.
2. **push 는 좁게, pull 은 넓게.** 자동으로 주는 것은 지금 하는 일과 맞는 문서의 한 줄 목록뿐이다. 본문은 AI 나
   사람이 고를 때만 준다. 프로젝트 전체의 문서는 찾을 수 있는 색인으로만 둔다.
3. **관계는 "문서 ↔ 프로젝트"가 아니라 "문서 ↔ 범위"이다.** 범위는 스레드, 파일 경로, 작업이다. 서버 작업 세션에
   GUI 티켓을 주지 않으려면 문서가 어떤 코드 경로와 함께 다뤄졌는지를 알아야 한다.
4. **늦게 묶는다.** 세션을 열 때는 초점을 모른다. AI 가 파일을 만지기 시작한 뒤에 맞는 문서를 준다.
5. **읽은 것은 다시 주지 않는다.** 스레드가 문서의 어느 버전까지 읽었는지 기록하고, 그 뒤의 변경분만 준다.
6. **장부는 사건을 가지지 않는다.** 장부는 "문서 ↔ 범위" 관계와 문서의 버전만 가진다. git 과 파일시스템의 변경은
   저장소에서 일어난 사건이고 kernel 의 사건 기록에 쌓는다 ([plan 20 §4.1](20-akra-observe-and-offer.md), 제안).
   장부는 그 사건을 읽어 `path` 범위를 잇는 소비자이다 (3단계).

## 구조

```text
신호 수집 ──> 인식기 ──> 장부 ──> 전달 조정 ──> AI / 사람
(스레드 기록, git)        (문서, 범위, 읽은 버전)
                              ↑
                         신선도 확인 (MCP hub, Jira REST, gh)
```

### 인식기 (외부 서비스를 늘리는 자리)

`src/domain/work_context.rs` 의 `ExternalResourceRecognizer` 이다. 서비스 하나가 구현 하나이다.

```text
kind() -> "notion" | "jira" | "github" | …
recognize(주소의 호스트와 경로) -> 문서(kind, key, url, title_hint) 또는 없음
```

- 새 서비스는 구현 하나를 `external_resource_recognizers()` 에 더한다. 장부, 수집기, Gateway, Desktop 은 종류
  이름만 다루므로 바꾸지 않는다. Desktop 은 모르는 종류를 종류 이름 그대로 보인다.
- `(kind, key)` 가 같으면 같은 문서이다. Notion 은 페이지 id, Jira 는 `사이트/키`, GitHub 는 `owner/repo#번호` 이다.
- 변경 확인(2단계)은 종류마다 제공자(`ExternalResourceVersionPort`: `kind`, `current_version`)를 따로 둔다. 인식과
  조회는 다른 경계이다. 제공자가 없는 종류의 문서는 바뀜을 확인하지 않는다. 변경 내용(`changes`)은 제안이다.

### 장부

`$AKRA_HOME/work-context/ledger.sqlite`, 사용자당 하나이다.

| 표 | 내용 |
|---|---|
| `resources` | 문서: `kind`, `key`, 주소, 제목 힌트 |
| `links` | 문서 ↔ 범위(`scope_kind`, `scope_id`), 처음 본 곳(`user`, `agent`, `tool`), 처음 본 시각 |
| `scan_markers` | 범위마다 마지막으로 읽은 위치 |
| `resource_versions` | 문서마다 마지막으로 확인한 버전과 그 시각. 문서의 값이므로 모든 범위가 함께 쓴다 |
| `read_versions` | 범위가 그 문서에서 읽은 버전. 확인한 버전과 다르면 "바뀜"이다 |

범위 종류는 글자이다. `thread` 는 수집기가 잇는다. `repository`, `task`, `path` 는 사람이나 AI 가 직접 잇는다
(아래 "3단계 첫 조각"). 표는 바꾸지 않았다.

### 수집기

- `WorkContextService` 가 스레드의 새 기록만 읽고(`thread/items/list` 를 새 것부터, 읽은 아이템에서 멈춤), 인식기로
  문서를 찾아 장부에 잇는다.
- 읽는 글: 사람과 AI 의 메시지, 실행한 명령, MCP 도구 인자. 명령 출력과 도구 결과는 읽지 않는다. 크고, 문서와
  무관한 주소가 많다.
- 주인은 Gateway 이다. 저장소 kernel 은 10분 쉬면 내려가므로 사용자 단위 장부의 주인으로 맞지 않는다.

## 1단계 (완료, 2026-11-11)

- Gateway 메서드 `akra/context/thread { threadId }` → `{ resources: [{ kind, key, url, title, source, firstSeenAt }] }`.
  부를 때 새 기록을 수집한 뒤 그 스레드의 문서를 돌려준다.
- 인식기: Notion 페이지, Jira 티켓(`/browse/KEY-123`, Cloud 와 Server), GitHub PR 과 issue.
- Desktop: 스레드를 열 때와 턴이 끝날 때 읽는다. 패널이 닫혀 있어도 한다. 상단 "문서 N" 버튼과 "관련 문서" 패널이
  종류별로 보여 준다. 링크는 기본 브라우저로 연다.
- 계층: Gateway `context.rs` → `WorkContextPort` → `WorkContextService` → `ThreadTranscriptPort`(app-server),
  `WorkContextStorePort`(SQLite).
- 확인 (실제 `akra-gateway`, 격리된 `AKRA_HOME`, 실제 저장된 스레드 8개, 내용은 출력하지 않고 개수만):
  문서 0~21개를 찾았다. 첫 수집 0.1~1.1초, 두 번째부터 약 80ms 였고 결과가 같았다. Desktop 화면 시험은 가짜
  Gateway 로 숨긴 창에서 돌렸다.
- 함께 알게 된 것:
  - `thread/items/list` 는 ephemeral 스레드에서 `not supported yet` 로 실패한다. 턴이 없는 새 스레드는 문서가 없다.
  - `thread/inject_items` 로 넣은 글은 모델 기록에만 들어가고 스레드 아이템 목록과 화면에는 나오지 않는다. 그래서
    4단계의 자동 한 줄은 사람에게 따로 보여야 한다.

## 2단계 첫 조각: GitHub 문서의 바뀜 (완료, 2026-11-11)

- 버전: GitHub PR 과 issue 의 `updated_at` 이다. 댓글, 라벨, 상태 변경이 이 값을 바꾼다. `gh api --hostname github.com`
  으로 읽는다 (`GithubResourceVersionAdapter`). 문서의 내용은 읽지 않고, 모델을 부르지 않는다.
- Gateway 메서드:
  - `akra/context/refresh { threadId }`: 수집한 뒤, 확인한 지 5분이 지난 문서의 지금 버전을 묻는다. 한 번에 문서
    20개까지 묻고, 3번 실패하면 멈춘다. 닿지 않은 문서도 5분 뒤에 다시 묻고, 다른 문서보다 뒤에 묻는다. 확인은
    Gateway 에서 한 번에 하나만 한다.
  - `akra/context/markRead { threadId, kind, key }`: 지금 확인한 버전을 그 스레드의 읽은 버전으로 한다.
  - 세 메서드의 `resources` 항목에 `changed`, `versionCheckedAt` 이 있다. `akra/context/thread` 는 장부의 값만
    쓰고 외부 서비스에 묻지 않는다.
- 읽은 버전: 스레드가 문서를 처음 확인한 버전이다. 그 뒤에 확인한 버전이 다르면 "바뀜"이다. 확인한 버전은 문서의
  값이다. 다른 스레드가 5분 안에 확인한 문서는 그 버전이 이 스레드의 읽은 버전이 된다.
- Desktop: 목록을 먼저 보이고 그 뒤에 `refresh` 를 부른다 (스레드를 열 때, 턴이 끝날 때, "새로 고침"). 열린
  스레드만 확인한다. 바뀐 문서에 "바뀜"을 보이고, 버튼은 `문서 N · 바뀜 M` 이다. 사용자가 바뀐 문서를 열면
  `markRead` 를 부른다. `refresh` 가 실패하면 목록을 그대로 둔다.
- 신원: `AKRA_GITHUB_TOKEN`, `GH_TOKEN`, `GITHUB_TOKEN` 순서로 찾고, 없으면 `gh` 에 저장된 로그인을 쓴다. 그
  계정이 볼 수 없는 문서는 닿지 않는 문서이다. 바뀜을 보이지 않는다.
- 확인: 단위 시험(서비스, 장부, Gateway, 키와 답의 검사), 실제 `gh` 로 공개 PR 하나의 `updated_at` 을 읽음,
  Desktop 화면 시험(가짜 Gateway, 숨긴 창).
- 한계:
  - 처음 확인하기 전에 바뀐 것은 모른다. AI 가 문서를 읽은 시각과 처음 확인한 시각 사이의 변경이다.
  - "읽음"은 사용자가 Desktop 에서 문서를 연 것이다. AI 가 문서를 다시 읽은 것은 아직 읽음으로 치지 않는다.
    읽은 버전은 Gateway 가 마지막으로 확인한 버전이다. 그 뒤에 또 바뀐 문서는 다음 확인에서 다시 "바뀜"이 된다.
  - 이 스레드의 AI 가 직접 바꾼 것(댓글, push)도 "바뀜"이 된다. 자기 변경을 빼는 것은 5단계의 일이다.
  - 무엇이 바뀌었는지는 보이지 않는다.

## 3단계 첫 조각: 저장소·작업·경로 범위의 직접 연결 (#2481 A03)

- `akra/context/attach { cwd, scope, url, source? }`: 문서 하나를 범위에 잇는다. 범위는 `repository`, `task`
  (`taskId`), `path`(저장소 기준 상대 경로)이다. 저장소는 planning 의 저장소 식별자이다. 같은 저장소의 worktree
  들은 같은 범위를 쓴다. 장부의 범위 id 는 저장소는 식별자, 작업과 경로는 `[식별자, 값]` JSON 배열이다.
- 잇을 때 버전 제공자에게 지금 버전을 묻고 그 범위의 확인 버전(`read_versions`)으로 적는다. 처음 값을 지킨다.
- `akra/context/list { cwd, scope }`: 장부의 값만 읽는다. 항목에 `confirmedVersion`, `currentVersion`, `changed` 가
  있다.
- 경로는 `\` 를 `/` 로, `.` 과 빈 조각을 빼서 한 모양으로 적는다. 절대 경로와 저장소 밖 경로는 거절한다. 링크는
  따라가지 않는다.
- 장부에는 문서의 식별자, 주소, 버전만 적는다. 본문과 Vault 에서 복원한 평문은 적지 않는다.
- 남은 일 (proposed): 범위의 `refresh` 와 `markRead`, 작업 id 의 존재 확인, 경로의 prefix 매칭·rename·symlink
  규칙, 선정과 제외 이유, pin/exclude, 버전 manifest 인계, 관찰기의 자동 연결, Desktop 화면.

## 남은 단계 (proposed)

2. **변경 확인의 남은 종류**: GitHub 는 끝났다 (위 "2단계 첫 조각"). Jira 는 Desktop 의 기존 로그인을
   재사용하는 역방향 버전 조회를 구현했다. 로컬 검증을 마쳤고 PR 전달은 진행 중이다. 자격 증명은 Electron main 에만
   두고, Gateway 가 버전 비교와 읽음 기준을 관리한다. 연결한 Desktop 이 없으면 건너뛴다.
   Notion 제공자도 구현하고 로컬 검증을 마쳤다.
   기존 `notion` MCP 로그인으로 `notion-fetch`의 `page_last_edited_at`을 읽는다. 커넥터의 `fetch` 별칭도
   지원한다. 실제 등록된 도구 스키마를 모델 턴 없이 확인했다. `notion-get-version-changes`는 편집 권한과
   시간 범위를 요구하므로, 현재 버전의 동등성만 필요한 제공자에는 쓰지 않는다. 읽기 권한만 있는 페이지도
   같은 경로로 처리한다.
5. **쓰기 승인**: MCP hub 의 쓰기 도구 호출을 Desktop 승인으로 보낸다. `mcp` 출처만 있는 변경은 AI 자신의 변경으로
   보고 알림에서 뺀다.

## 비용

- 수집, 변경 확인, 표시: 모델 토큰 0. app-server 조회, 정규 규칙, SQLite, 외부 서비스 조회뿐이다.
- AI 에게 주는 목록: 문서당 한 줄(약 15토큰), 상한이 있다.
- AI 가 변경분이나 전체를 읽을 때: 읽은 분량만큼이다. 변경분을 먼저 주어 전체 읽기를 줄인다.
- 절감 효과는 측정해야 안다. 같은 작업을 이 기능이 있을 때와 없을 때로 돌려 토큰을 비교하는 기준을 3단계 전에 정한다.

## 한계와 열린 질문

- 링크 없이 키만 쓴 Jira 언급(`ABC-123`)과 제목만 말한 Notion 문서는 찾지 못한다.
- 흔적이 없는 새 문서는 범위를 모른다. 검색으로만 나온다.
- 폴더 구분이 약한 저장소에서는 경로 기준 연결의 정확도가 떨어진다. 그래서 자동 전달은 한 줄과 상한으로 묶는다.
- 처음 여는 아주 긴 스레드는 최근 5,000 아이템만 본다.
- `akra` 가 PATH 에 없는 환경에서는 에이전트가 `akra mcp`, `akra context` 를 실행하지 못한다.
- `akra mcp login` 이 app-server 에 `timeoutSecs` 를 넘기지 않아 app-server 의 기본 제한 시간에 먼저 끝난다.

### A03 범위 버전 확인 및 읽음 (첫 조각, #2823)

- `akra/context/refreshScope { cwd, scope }`: 기존 확인 주기와 실패 예산 내에서 연결된 문서의 버전을 갱신한다.
- `akra/context/markScopeRead { cwd, scope, kind, key, observedVersion }`: 실제 표시한 현재 버전만 그 범위의 읽음으로 기록한다. 누락·낡은 버전은 거절하며 다른 범위의 읽음은 바꾸지 않는다.
- 기존 스레드 계약과 원격 호스트 차단은 유지한다. 아래 두 번째 조각에서 task 존재 검사와 선정 이유, 명시적 pin/exclude를 연결했다.


### A03 범위 선택과 CLI (#2823, #2824)

- 기존 `list`/attach/refreshScope/markScopeRead는 정확한 범위의 장부를 관리한다. 작업 범위는 현재 planning authority에 실제 ID가 있을 때만 허용한다. 경로는 현재 Git worktree root 기준의 정규화된 구간이며 저장소 밖, .git, 모호한 Windows 경로, symlink/reparse point를 거절한다. 삭제된 경로의 장부는 보존하고 rename은 새 경로로 명시적으로 연결한다. 경로 대소문자는 Git 경로의 표기대로 비교한다.
- `akra/context/select {cwd, taskId?, paths?}`는 본문·모델 호출 없이 선택 후보의 URI/버전과 `selected`, `reason`, `matchedScope`를 반환한다. 작업 링크, 가장 구체적인 경로 prefix(완전한 경로 구간), 넓은 저장소 링크 순으로 중복을 제거한다. task/path 초점이 있으면 저장소에만 연결된 문서는 repository_only로 제외한다. 다른 prefix의 문서는 후보가 아니다.
- `akra/context/setPreference {cwd, url, preference}`는 저장소 전체에 적용하는 explicit pin/exclude/automatic을 SQLite에서 원자적으로 교체한다. 고정은 최우선 선택, 제외는 자동 선택보다 우선, automatic은 override를 없앤다. 처음 고정한 문서는 명시적으로 저장소에도 연결하여 버전을 확인할 수 있고, 고정 해제는 발견 이력을 삭제하지 않는다. 로컬 운영자 요청이며 검증된 사람 승인이나 실행 권한을 새로 부여하지 않는다. 원격 호스트에는 로컬 장부를 공개하지 않는다.
- 경로 32개/조상 256개 상한을 둔다. task/path 선택과 선호도 조회는 장부의 마지막 확인 버전을 읽으며 외부 서비스를 호출하지 않는다. 실제 갱신은 정확한 범위의 refreshScope에 맡긴다.
- `akra context list --task-id T-1 --path src/a.rs --json`, `akra context show --kind github --key 'a/b#2' --task-id T-1 --json`, `akra context changes --task-id T-1 --json`: 같은 선택 계약을 사용한다. show는 하나의 메타데이터/원본 URI를 반환하고 본문은 기존 허용된 provider read로 선택해서 읽는다. changes는 선택된 후보 중 장부에서 확인한 버전 차이만 표시한다. `refresh`는 한 정확한 범위를 갱신하며 `preference pin|exclude|automatic --url ... --confirm true --json`은 명시적 선택 변경이다. --workspace로 다른 checkout을 지정할 수 있다. Gateway가 없으면 JSON 오류/exit 1이며 직접 장부를 열지 않는다. 기존 생성 skill에 읽기 명령 안내 한 줄만 추가한다.

### A03 메타데이터 검색 (#3487)

- `akra context search --query '장애 대응' --task-id T-1 --path src/a.rs --json`은 로컬 Gateway의 `akra/context/search`를 호출한다. SQLite FTS5는 문서 종류, 식별자, 제목을 검색한다. 입력은 인용된 검색 문구로 처리한다. 기본 토크나이저에서는 `장애 대응`과 `장애대응`이 서로 다른 검색어다.
- 선택된 범위에서 일치한 문서와 저장소 고정을 반환한다. 명시한 제외는 검색 결과에서 빠진다. 결과에는 같은 범위의 출처, 마지막 관측 버전과 확인 시각이 들어 있다. 검색은 외부 제공자나 모델을 호출하지 않는다.
- `akra context rename --url <url> --title <title> --confirm true --json`은 연결된 문서의 장부 제목을 정정한다. 같은 문서 ID의 모든 연결이 이 제목을 표시한다. `akra context unlink --url <url> --confirm true --json`은 정확한 범위의 연결과 읽음 기준을 삭제한다. 작업이나 경로에는 `--task-id` 또는 `--path`를 지정한다. 다른 범위의 연결과 별도로 설정한 고정·제외는 보존한다. 외부 문서 이름이나 접근 권한은 제공자에서 관리한다.
- 기존 장부는 첫 접근 때 색인을 한 번 만든다. 제목 변경과 연결 삭제는 장부 트랜잭션에 포함된다. 색인에 저장하는 값은 문서 종류, 식별자, 제목이다. 본문과 Vault 평문은 입력에서 제외한다. 원격 프로필에는 로컬 장부 검색 결과를 반환하지 않고 제목·연결 편집을 거절한다.

### A03 자동 경로 연결 (#3486)

- 로컬 Gateway가 시작과 완료를 확인한 턴에서 문서와 파일 변경 메타데이터를 읽는다. 같은 턴에 문서가 하나면 완료된 파일 변경의 폴더를 연결한다. 저장소 루트의 파일은 파일 자체를 연결한다. 문서가 여럿이면 파일 변경과 커밋을 문서에 추정 연결하지 않는다.
- 같은 저장소의 커밋 URL은 전체 SHA와 checkout 또는 origin의 도달 가능성을 확인한다. PR URL은 PR 자체를 문서로 사용한다. GitHub가 확인한 base와 head를 로컬 Git 객체에서 확인한 뒤 merge base부터 PR head까지의 파일 경로를 구한다. 필요한 객체가 로컬에 없으면 연결을 보류한다.
- 현재 작업 트리 기준 상대 경로만 저장한다. 저장소 밖 경로, symlink, reparse point는 거절한다. 이름이 바뀌면 새 경로에 연결하고 예전 경로를 근거에 남긴다. 삭제된 경로에 새 연결을 만들지 않는다. 기존의 직접 연결과 고정·제외 규칙은 유지한다.
- 연결과 턴 근거를 같은 장부 트랜잭션에 쓴다. 동일 턴을 다시 받아도 연결을 중복 생성하지 않는다. 관측에는 근거 출처, 파일 변경 ID 또는 Git SHA, 확인한 파일 경로와 장부가 아는 문서 버전이 있다. `akra context observation --thread-id <id> --turn-id <id> --json`에서 연결과 보류 사유를 확인한다. 조회에는 같은 저장소를 선택해야 한다.
- 자동 관찰은 턴 완료 뒤 별도 작업으로 실행한다. 문서 본문, 도구 결과, 패치 본문, Vault 평문은 장부와 모델에 보내지 않는다. [고정 사례 비교](../validation/context-selection-eval-v1.md#자동-경로-연결-비교-3486)

### Desktop 첨부 인계 접수 (#2825)

- 파일/행 및 diff 피드백 첨부의 원래 manifest ID를 실제 `turn/start` 또는 `turn/steer` 입력에 보낸다. 장부의 문서 식별자·버전·선정 이유와 제외한 첨부는 요청에 넣지 않는다. 승인된 Vault 공유본의 별도 인계 정책은 건드리지 않는다.
- 초안 카드는 원래 장부와 달라진 장부를 구별한다. 선택, 제외 이유, 관측 버전, 미확인 건수를 보여 준다. 동일 장부는 외부 최신성이나 읽음을 보증하지 않는다. 비교 실패 시 초안을 보존하고 보내지 않는다.
- Desktop 프로필은 Gateway 주소·worktree·스레드 범위에 요청 ID, 실제 보낸 manifest ID, 접수된 턴 ID만 기록한다. 응답 전에는 턴 ID를 기록하지 않는다. 이 상태로 연결이 끊기거나 앱을 다시 시작하면 결과 불명으로 남고, 대화 이력이나 알림으로 성공을 추정하거나 자동으로 재전송하지 않는다.
- 접수는 해당 RPC의 응답 확인일 뿐 모델의 읽음이 아니다. 새 manifest와 후속 전송으로 앞선 접수 기록을 바꾸지 않는다. 이 기록은 다른 클라이언트와 공유하지 않으며, 커널 인계 장부는 이 범위가 아니다.

### 4단계 승인한 문서 목록 전달 (#3488)

- 로컬 Desktop에서 `다음 턴에 관련 문서 보내기`를 연다. 작업 ID와 저장소 상대 경로를 지정할 수 있다. Gateway가 확인한 현재 스레드의 저장소와 초안에 포함한 파일 경로를 사용한다.
- `자료 확인`은 고정, 작업, 경로, 저장소 순으로 확인 버전이 있는 문서를 최대 세 건 표시한다. 사용자가 제외한 문서는 후보에서 빠진다. `자료와 함께 보내기`를 누르면 표시한 문서 종류, 식별자, 장부의 관측 버전을 별도 참조 자료로 사용자 턴에 붙인다. 본문, Vault 평문, URL은 입력에서 제외한다.
- 초안이나 선택 범위가 바뀌면 다시 검토한다. Gateway는 120초 안에 같은 연결에서 들어온 승인을 한 번만 사용한다. 전송 직전에 스레드, 범위, 원본 manifest를 확인한다. 로컬 연결이 끊기거나 장부의 관측 버전과 선택이 달라지면 전송을 거절한다. 기본 `보내기`는 문서 목록을 붙이지 않는다.
- Gateway는 원본 manifest ID와 요청 ID를 기록한다. 같은 요청의 정상 응답을 받은 뒤 실제 턴 ID를 기록한다. 응답을 잃으면 접수 여부를 추정하거나 자동 재전송하지 않는다. [고정 과제 비교](../validation/context-selection-eval-v1.md#승인한-문서-목록-비교-3488)

### 작업 실행 인계 (#3412)

- Gateway 커널은 실행 슬롯의 lease에 있는 task ID로 범위 문서 manifest를 저장한다. 새 worker의 첫 입력에 같은 task ID와 manifest ID를 넣는다.
- 입력은 선택된 문서의 종류, 식별자, 관측 버전과 선택 이유를 담는다. 본문과 원본 URL은 장부의 별도 조회 경계에 둔다.
- 선택된 문서가 없으면 문서 항목을 생략한다. 장부 조회에 실패하면 입력에 manifest를 가져오지 못했다고 표시한다.
