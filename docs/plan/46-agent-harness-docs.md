# 46. 에이전트 하네스 문서 구조: 짧은 지도, 저장소 스킬, 결정적 검사

상태: **완료**. 사람이 Q-46-1 – Q-46-5 를 모두 권장안으로 골랐다 (2026-12-18, §13). H1 (문서 검사기 `scripts/agent/check-agent-docs.mjs`, `desktop/CLAUDE.md`) , H2 (지도 `AGENTS.md`, `docs/plan/AGENTS.md`, `Dev Gate` 의 검사기 단계), H3 (스킬 `akra-deliver`), H4 (스킬 `akra-boundaries`, 경계 규칙의 `fix`), H5 (스킬 `akra-gateway-probe`), H6 (기획 상태 닫힌 목록, 생성 목록 `docs/plan/README.md`), H7 (hooks 가드 `scripts/agent/guard-tool-use.mjs`), H8 (`.omo/`, `graphify-out/`, `docs/reviews/`, TUI `artifacts/` 정리) 를 구현했다. H9 (에이전트 개인 메모리가 저장소 스킬을 가리키게 줄임) 는 저장소 밖에서 끝냈다. · 기준일: 2026-12-18 (Asia/Seoul) · 기준 커밋: `bbbea2804` (`origin/dev`) ·
관련: [개발 안내](../reference/development.md), [문서 지도](../README.md), [plan 44 기획 화면](44-plan-screen-scenarios.md)

## 한 줄 요약

`AGENTS.md` 를 100 줄 이하의 지도로 줄인다. 여러 단계의 작업 절차는 저장소 스킬 (`.agents/skills/`, Claude 는
`.claude/skills/` 연결) 로 옮기고, 판단이 필요 없는 단계는 스크립트가 한다. 지킬 규칙은 글보다 검사로 두고, 검사의 실패
메시지가 고치는 방법을 말한다. 문서의 형식과 신선도도 결정적 검사기 (`scripts/agent/check-agent-docs.mjs`) 가 `Dev Gate` 에서
본다. 개인 메모리에만 있는 작업 절차는 저장소로 옮겨서 Codex 와 Claude 가 같이 본다.

## 1. 사용자가 원하는 것 (요청 2026-12-18)

- 문서 구조를 개선한다. 대상: `AGENTS.md`, 문서 디렉터리 구조, 문서 쓰는 방법, 스킬의 위치.
- OpenAI 가 Codex 로 Codex 를 만들면서 쓴 하네스 문서 구조 글을 찾는다. 그 글은 시간이 지났으므로 Claude 와 다른 도구의
  지금 상태도 조사한다.
- 이 저장소에서만 쓰는 결정적 스크립트 (Python, shell 등) 를 포함한다. 예: 아키텍처 경계 검사를 LLM 판단에 다 맡기지 않고,
  스킬 안의 스크립트가 검사한다. 경계 시험 코드는 이미 있다.

## 2. 조사 (2026-12-18 확인)

출처 번호는 §14 에 있다. 로컬 도구: Claude Code 2.1.352, Codex CLI 0.172.0.

### 2.1 OpenAI 의 하네스 엔지니어링 글 (2026-02-11) [S1]

- `AGENTS.md` 는 약 100 줄의 목차 (지도) 이다. 기준 기록 (system of record) 은 구조화된 `docs/` 이다.
- "큰 AGENTS.md 하나" 는 실패했다. 이유: 문맥은 적은 자원이다. 너무 많은 지시는 지시가 아니다. 바로 낡는다. 기계로 검사할
  수 없다.
- 에이전트는 작고 안정된 입구에서 시작하고, 다음에 볼 곳을 배운다 (progressive disclosure).
- 그들의 배치: 루트 `AGENTS.md`, `ARCHITECTURE.md`, `docs/{design-docs, exec-plans/{active, completed},
  tech-debt-tracker.md, generated, product-specs, references}`, `docs/{DESIGN, FRONTEND, PLANS, PRODUCT_SENSE, QUALITY_SCORE,
  RELIABILITY, SECURITY}.md`.
- 아키텍처 규칙은 custom linter 와 구조 시험이 강제한다. 오류 메시지에 고치는 방법을 넣어 에이전트 문맥에 주입한다.
- CI 가 문서의 최신성, 상호 링크, 구조를 검사한다. 정기 doc-gardening 에이전트가 낡은 문서를 찾고 고치는 PR 을 연다.
- 계획은 1급 산출물이다. 진행 중 계획, 끝난 계획, 기술 부채를 버전 관리한다.
- 에이전트가 실행 중에 볼 수 없는 지식은 없는 것과 같다 (Slack 의 결정, 문서 도구, 사람의 머리).

### 2.2 그 뒤에 바뀐 것 (2026-01 – 2026-12)

| 날짜 | 무엇 | 출처 |
| --- | --- | --- |
| 2026-01-23 | Codex 는 `AGENTS.md` 를 user 메시지로 넣는다. 합의 기본 상한은 32 KiB 이다 | [S2] |
| 2026-02-23 | 긴 작업은 저장소의 `prompt.md`, `plans.md`, `implement.md`, `documentation.md` 를 기준으로 한다 | [S3] |
| 2026-04-27 | Symphony: 팀의 작업 흐름을 저장소의 `WORKFLOW.md` 에 둔다. 에이전트가 실수하면 guardrail 과 skill 을 더한다 | [S4] |
| 2026-09-11 | OpenAI: 지시를 자주 다시 보고, 필요 없으면 지운다. 편집마다 문서 묶음이나 저장소 지도를 요구하는 것은 과하다. `SKILL.md` 는 문서와 스크립트를 가리키는 최소 라우터이다 | [S5] |
| 2026-09-18 무렵 | Claude Code v2.1.277 부터 `AGENTS.md` 를 직접 읽는다. 기본 모드에서는 `CLAUDE.md` 가 있으면 `AGENTS.md` 를 읽지 않는다 | [S9] |
| 2026-09-30 | `openai/codex` 가 루트 `AGENTS.md` (320 줄) 와 저장소 스킬 전부를 지웠다 (PR #49713, 19 파일, 2,310 줄 삭제). 이유는 PR 에 없다. 중첩 `AGENTS.md` 는 남았다 | [S6] |
| 2026-10-14 | 지시 하나를 실측으로 고른다: 그 지시가 잘못 이끈 지난 세션의 프롬프트를 같은 스냅샷에서 지시가 있을 때와 없을 때 두 번 다시 돌리고, 품질, 도구 호출, 토큰, 시간을 비교한다 | [S21] |
| 2026-10-22 | Agent Skills 표준이 Agentic AI Foundation 으로 갔다. `AGENTS.md` 는 2025-12-09 에 갔다 | [S12], [S13] |
| 2026-11-24 | 운영 runbook 은 스킬로 만든다. 에이전트의 자료 접근은 읽기 전용의 작은 범위에서 시작하고 필요할 때 넓힌다 | [S22] |
| 2026-12 | Codex 문서는 `learn.chatgpt.com` 으로 옮겼다. 저장소 스킬은 `.agents/skills/`, hooks 는 기본으로 켜짐 (`.codex/hooks.json`), rules 는 실험 (`.codex/rules/*.rules`). 프로젝트 `.codex/` 는 신뢰한 프로젝트에서만 읽는다. CLI 0.176.0 부터 스킬 목록에 설명이 없다 (이름과 위치만) | [S7] |

### 2.3 도구별 지금 동작

| 항목 | Codex | Claude Code |
| --- | --- | --- |
| 루트 지시 | `AGENTS.md`. 저장소 루트에서 cwd 까지 폴더마다 하나, 합 32 KiB | `CLAUDE.md`. 이 저장소는 `@AGENTS.md` 한 줄 (공식 권장과 같다). 파일마다 200 줄 아래 권장 |
| 하위 폴더 지시 | 기본 지시문: 고친 파일을 덮는 `AGENTS.md` 를 모두 따르고, 깊은 파일이 이긴다 [S8] | 하위 `CLAUDE.md` 는 그 폴더의 파일을 읽을 때 읽는다. `CLAUDE.md` 가 있는 저장소에서는 하위 `AGENTS.md` 를 읽지 않는다 (문서 기준, 실측하지 않음) [S9] |
| 경로 범위 규칙 | 없다. 중첩 `AGENTS.md` 만 | `.claude/rules/*.md` 의 `paths:` |
| 스킬 위치 | `.agents/skills/` (cwd 에서 루트까지), symlink 를 따른다 | `.claude/skills/` 만. `.agents/skills` 요청 이슈는 열려 있다 [S10] |
| 스킬 목록 예산 | 문맥의 2% (모르면 8,000 자) | 문맥의 1%, 스킬마다 1,536 자 |
| 결정적 강제 | hooks: `PreToolUse` 등, 종료 코드 2 로 막는다. hook 마다 해시로 신뢰한다. rules 는 실험 | hooks: `.claude/settings.json`, 종료 코드 2 로 막는다. "매번 일어나야 하는 일은 hook 으로" |
| 서로 읽기 | `CLAUDE.md` 를 읽지 않는다 (`/import` 로 한 번 복사만) | 조건부로 `AGENTS.md` 를 읽는다 |

다른 도구: `.agents/skills/` 는 Copilot, Grok Build (옛 Cursor), Gemini CLI 도 읽는다 [S20]. 도구 중립의 경로 범위 규칙은 없다.
도구 사이에서 통하는 범위 지정은 중첩 `AGENTS.md` 뿐이다.

### 2.4 실측 자료

- 저장소 context 파일 [S14]: LLM 이 만든 파일은 성공률이 0.5–2% 내려가고 비용이 20% 넘게 오른다. 사람이 쓴 파일은 성공률이
  2.4% 오르지만 유의하지 않다. 저장소 개요는 도움이 되지 않는다. 권고: README 에 없고 에이전트에게 꼭 필요한 지시만 쓴다.
- `AGENTS.md` 가 있으면 실행 시간이 28.6%, 출력 토큰이 16.6% 줄고 완료율은 비슷하다 [S15].
- Vercel [S16]: 스킬을 기본으로 두면 53% (56% 는 스킬을 부르지 않았다). 스킬을 부르라는 명시 지시가 있으면 79%.
  `AGENTS.md` 의 압축한 문서 색인은 100%.
- 스킬 [S17]: 사람이 다듬은 스킬은 +16.2pp, 모델이 스스로 만든 스킬은 −1.3pp. 스킬 98 개 중 92 개는 효과가 없었다.
  스킬 202 개의 묶음에서는 통과율이 최대 21% 내려갔다 (원인: 엉뚱한 스킬을 고름).
- 실무자 [S18], [S19]: `AGENTS.md` 의 줄마다 실제로 겪은 잘못된 행동이 근거이다. 검사는 될 수 있는 대로 앞에 두고, linter
  메시지에 고치는 방법을 쓴다.

### 2.5 이 계획이 따르는 원칙

| id | 원칙 | 근거 |
| --- | --- | --- |
| R1 | 저장소가 기준이다. 에이전트가 쓰는 절차는 저장소에 둔다. 개인 메모리에만 있는 절차는 다른 도구가 보지 못한다 | [S1] |
| R2 | 늘 읽히는 글은 짧은 지도이다. 루트 `AGENTS.md` 는 100 줄 이하이고, 실제 실수에서 나온 규칙만 둔다 | [S1], [S14], [S18] |
| R3 | 지킬 규칙은 글보다 검사로 둔다. 검사 메시지가 고치는 방법과 문서를 말한다. 검사가 강제하는 규칙의 설명은 지도에서 뺀다 | [S1], [S9], [S19] |
| R4 | 원본은 하나이고, 도구별 연결은 얇다: `CLAUDE.md` = `@AGENTS.md`, `.claude/skills/<이름>` → `.agents/skills/<이름>` | [S9], [S20] |
| R5 | 스킬은 적게 두고 사람이 다듬는다. 스킬 본문은 라우터이고, 판단이 필요 없는 단계는 스크립트가 한다. 지도에 스킬 색인을 둔다 (자동 호출만 믿지 않는다) | [S5], [S16], [S17] |
| R6 | 문서의 신선도도 기계로 본다: 링크, 상태, 생성한 목록 | [S1] |
| R7 | 지시는 다시 보고 지운다. 모델이 좋아지면 필요 없는 지시가 생긴다 | [S5], [S6] |

## 3. 지금 구조 (2026-12-18, `bbbea2804`)

| 무엇 | 지금 | 이 계획에 주는 뜻 |
| --- | --- | --- |
| 루트 `AGENTS.md` | 76 줄, 영어. "Fast Path" 9 항목 중 여러 개가 3–4 줄의 CI 세부 (after-merge, Promote Prerelease) | 지도와 세부가 섞였다. CI 세부는 매 세션 읽을 필요가 없다 |
| `CLAUDE.md` | `@AGENTS.md` 한 줄 | 공식 권장과 같다. 그대로 둔다 |
| 하위 지시 | `desktop/AGENTS.md` (45 줄) 하나. `desktop/CLAUDE.md` 는 없다 | Claude 는 `desktop/AGENTS.md` 를 읽지 않을 수 있다 (§2.3) |
| 두 번째 지도 | `docs/agent/README.md` (13 줄) 가 `AGENTS.md` 의 "Open Only When Needed" 와 겹친다 | 지도가 둘이다 |
| `.gemini/styleguide.md` | 19 줄, `AGENTS.md` 의 배달 규칙을 다시 쓴다. 시험 `gemini_guidance_delegates_to_the_authoritative_delivery_contract` 가 그 문구 10 개를 고정한다 | 같은 규칙을 두 곳에서 고친다 |
| 문서 지도 | `docs/README.md` 와 `docs/ko/docs-map.md` 가 기획 목록을 손으로 쓴다 | 이미 어긋났다: 지도는 plan 44 를 "S1–S4" 로, 기획 머리말은 "S1 – S4, S7 – S9" 로 쓴다 |
| 기획 상태 | 기획 파일 87 개 (하위 폴더 포함). 상태 줄 형식이 여럿이다 (`상태:`, `- 상태:`, `상태 ·`). 5 개는 처음 12 줄에 상태가 없다 | 기계로 읽지 못한다. 끝난 기획과 제안을 구별하기 어렵다 |
| 큰 참조 문서 | `current-product.md` 1,697 줄, `architecture.md` 1,115 줄, `ci-quality.md` 1,055 줄 | 이 계획 밖 (§4.1) |
| 개발 스킬 | 없다. `assets/app-server/skills/` 의 6 개는 제품 스킬이다 (Akra 가 사용자의 Codex 턴에 넣는다) | "skill" 이 두 뜻이다. 이름과 위치로 나눈다 |
| 결정적 검사 | 많다: `agent-plan.mjs`, `check_crate_boundaries.mjs`, `check-plan-screens.mjs`, `generate-kernel-skill.mjs`, `tests/architecture_boundaries.rs` (10,247 줄, 시험 104 개) | 경계 시험의 메시지는 `<경로>:<줄>: <글> matched <패턴> in rule <이름>` 이다. 고치는 방법이 없다 |
| hooks | Claude 와 Codex 모두 없다. `.codex` 는 `.gitignore` 에 있다 | "Never" 규칙이 글로만 있다. 실제 사례: 맨 `gh api` 가 기본 `gh` 신원 (RefinedStone 이 아님) 으로 PR 댓글을 썼다 (2026-12-03, #3156) |
| 저장소 밖 절차 | Claude 개인 메모리에만 있다: RefinedStone PR 토큰 경로, 리뷰를 작성자로 거르지 않고 모든 종류를 읽기, 리뷰 스레드 해결, 실제 Gateway 확인 (짧은 `AKRA_HOME`), worktree 의 `node_modules` 링크 금지, macOS `TMPDIR` symlink 시험 실패 | Codex 세션은 이 절차를 모른다. 리뷰를 놓친 사례가 2 건이다 (#2665, #3383) |
| 로컬 검사 범위 | `agent-plan.mjs --run` 은 루트 crate 의 한 줄 변경도 `full` 로 한다 (실측: `src/domain/mod.rs`, 이유 `root-consumer-requires-full`) | 사용자 전역 규칙 "관련 시험만, 전체는 먼저 묻는다" 와 다르다. Claude 는 전역 규칙을, Codex 는 `AGENTS.md` 를 따른다 (Q-46-5) |
| `AGENTS.md` 의 CI 범위 | `scripts/ci-dev-policy.json` 의 `globalPaths` 에 있다 | `AGENTS.md` 만 고친 PR 도 넓은 `Dev Gate` 를 돈다. 조각 H2 의 비용이다 |
| 낡은 자료 | `.omo/` 63 파일 (마지막 2026-11-19), `graphify-out/` 6 (2026-07-30), TUI 증거 `artifacts/` 48, `docs/reviews/` 5, `docs/` 안에서 경로에 TUI 나 terminal 이 있는 파일 59 | 검색 잡음이다. 일부는 시험과 workflow 가 읽는다 (§9) |

## 4. 목표 구조

### 4.1 범위

한다:

- 루트 `AGENTS.md` 를 지도로 다시 쓴다. 하위 `AGENTS.md` 마다 `CLAUDE.md` 연결을 둔다.
- 개발 스킬 3 개와 그 스크립트를 만든다 (§6).
- 문서 검사기와 고치는 방법이 있는 검사 메시지를 만든다 (§7).
- 기획 상태의 닫힌 목록과 생성한 기획 목록을 만든다 (§8).
- 개인 메모리의 작업 절차를 저장소로 옮긴다 (§10).
- 결정에 따라: hooks 가드 (Q-46-3), 낡은 자료 정리 (Q-46-4), 로컬 검사 범위 (Q-46-5).

하지 않는다:

- OpenAI 의 `docs/` 이름을 따라 폴더를 바꾸지 않는다. 지금 폴더가 같은 역할을 한다 (§4.3). 경로를 바꾸면 링크, 시험,
  검사기가 깨진다.
- `QUALITY_SCORE.md` 와 정기 doc-gardening 에이전트를 두지 않는다. 모델 턴 비용이 들고 (Codex 토큰 최소화 규칙), 결정적
  검사기가 신선도의 기계 부분을 맡는다.
- `.claude/rules/` 를 쓰지 않는다. Codex 에 같은 기능이 없다. 중첩 `AGENTS.md` 가 두 도구에서 통한다.
- 큰 참조 문서를 나누지 않는다. 에이전트는 `rg` 로 절을 찾는다. 나누면 링크 비용이 크다. 문서 검사기가 생긴 뒤 다시 본다.
- `tests/architecture_boundaries.rs` 를 나누지 않는다. 메시지만 고친다.
- Claude subagent (`.claude/agents/`), plugin, Codex `.codex/rules` 는 쓰지 않는다.
- 지시를 바꿀 때 지난 세션을 다시 돌려 비교하는 실측 [S21] 은 기본 절차로 두지 않는다. 모델 턴이 든다 (Codex 토큰 최소화
  규칙). 사람이 허락할 때만 한다.

### 4.2 파일 배치

```text
AGENTS.md                       지도, 100 줄 이하, 영어 (§5)
CLAUDE.md                       @AGENTS.md (그대로)
desktop/AGENTS.md               (있음) Desktop 규칙
desktop/CLAUDE.md               새: @AGENTS.md
docs/plan/AGENTS.md             새: 기획 쓰는 규칙 (번호, 머리말, 사용자 화면). 루트의 기획 규칙을 옮긴다
docs/plan/CLAUDE.md             새: @AGENTS.md
docs/plan/README.md             새: 생성한 기획 목록 (번호, 제목, 상태, 기준일)
.agents/skills/<이름>/SKILL.md  새: 개발 스킬 원본. Codex, Copilot, Grok Build, Gemini CLI 가 읽는다
.agents/skills/<이름>/scripts/  그 스킬만 쓰는 스크립트 (있을 때만)
.claude/skills/<이름>           새: ../../.agents/skills/<이름> 으로 가는 symlink (Q-46-1)
scripts/agent/                  새: 에이전트용 결정적 스크립트 중 CI 나 다른 스크립트도 쓰는 것 (Q-46-2)
.claude/settings.json           새 (Q-46-3): PreToolUse 가드
.codex/hooks.json               새 (Q-46-3): 같은 가드
assets/app-server/skills/       (있음) 제품 스킬. 개발 스킬과 섞지 않는다
```

`docs/agent/README.md` 는 지운다 (지도는 `AGENTS.md` 하나).

### 4.3 OpenAI 의 배치와 대응

| OpenAI [S1] | Akra 지금 | 결정 |
| --- | --- | --- |
| `AGENTS.md` (약 100 줄 지도) | `AGENTS.md` 76 줄 (지도와 세부) | 지도로 다시 쓴다 (§5) |
| `ARCHITECTURE.md` | `docs/reference/architecture.md` | 그대로. 루트 파일을 새로 만들지 않는다 |
| `docs/design-docs/`, `core-beliefs.md` | `docs/design/`, plan 18, plan 19 | 그대로. 원칙은 지도의 짧은 줄 |
| `docs/exec-plans/active`, `completed` | `docs/plan/` (한 폴더, 상태 줄) | 폴더를 나누지 않는다. 경로가 링크, 검사기의 번호, 시험에 묶였다. 상태 머리말과 생성 목록으로 대신한다 (§8) |
| `tech-debt-tracker.md` | 없다. 기획마다 "남긴 것" | 만들지 않는다. 필요하면 생성 목록에 열을 더한다 |
| `docs/generated/` | `schema/*.json`, 생성한 kernel skill, Desktop protocol | 그대로. 생성물은 "손으로 고치지 않음" 검사가 있다 |
| `product-specs/` | `docs/reference/current-product.md` | 그대로 |
| `references/*-llms.txt` | `docs/competitive/` | 그대로 |
| custom linter, 고치는 방법이 있는 메시지 | 경계 시험 (메시지에 고치는 방법 없음) | 메시지에 고치는 방법을 더한다 (§7.2) |
| doc-gardening 에이전트, `QUALITY_SCORE.md` | 없다 | 하지 않는다 (§4.1). 결정적 문서 검사기 (§7.1) |

### 4.4 무엇을 어디에 쓰는가

| 내용 | 둘 곳 | 쓰는 규칙 |
| --- | --- | --- |
| 모든 세션에 필요한 것: 지도, 명령, 검사가 잡지 못하는 금지 | 루트 `AGENTS.md` | 100 줄 이하. 한 줄에 규칙 하나. 실제 실수에서 나온 규칙만 |
| 한 폴더에서만 맞는 규칙 | `<폴더>/AGENTS.md` + `<폴더>/CLAUDE.md` (`@AGENTS.md`) | 루트 지도에 이름을 둔다. 실제 반복된 실수가 있을 때만 만든다 |
| 여러 단계의 작업 절차 | `.agents/skills/<이름>/SKILL.md` | 본문은 라우터. 단계는 명령. 판단이 필요한 곳만 글 |
| 같은 입력에 같은 답이 나와야 하는 일 | `scripts/agent/` 또는 스킬의 `scripts/` (Q-46-2) | 아래 "스크립트 규칙" |
| 매번 지켜야 하는 금지 | 시험, `Dev Gate` 검사, hook | 실패 메시지에 고치는 방법 (§7.2) |
| 지금 제품 동작 | `docs/reference/` | 지금 규칙 (영어 원본과 `docs/ko/` 번역) |
| 앞으로 할 일 | `docs/plan/` | 상태 머리말 (§8) |
| 증거 | `docs/validation/` | 지금 규칙 |
| 개인 취향, 계정, 이 기계의 사정 | 도구의 개인 메모리 | 저장소에 넣지 않는다 (공개 저장소) |

언어: `AGENTS.md`, 하위 `AGENTS.md`, `SKILL.md` 는 영어 (지금과 같다). 기획은 한국어.

스크립트 규칙 (agentskills.io 의 스크립트 안내 [S11] 와 같은 방향):

- `--help` 가 있다. 대화형 입력이 없다.
- 결과는 stdout 의 JSON 한 개, 진단은 stderr 이다. 출력은 작게 한다 (도구 출력은 1–3 만 자에서 잘린다).
- 종료 코드: 0 성공, 1 실행 오류, 2 검사 실패 또는 거절.
- 원격 쓰기와 파일 삭제는 `--apply` 가 있을 때만 한다. 없으면 할 일만 보인다.
- 실패 메시지는 무엇이 틀렸는지, 무엇을 기대했는지, 무엇을 할지 말한다.
- Node 기본 모듈 또는 bash 만 쓴다 (설치 없이 돈다). 작은 시험이 옆에 있다 (`*.test.mjs`).

## 5. 루트 `AGENTS.md` 의 모양

아래는 목차이다. 실제 글은 조각 H2 에서 쓴다. 지금의 줄은 셋 중 하나로 간다: 지도에 남김, 하위 `AGENTS.md` 나 스킬로 옮김,
검사가 강제하면 지움.

```markdown
# Akra Agent Guide
<제품 2 줄: Akra, codex app-server, akra 명령, 커널 방향>

## Map
| Need | Open |   (현재 동작, 아키텍처, 개발·배달, 기획 목록, 검증 방법, CI 계약)

## Local guides
- desktop/AGENTS.md, docs/plan/AGENTS.md

## Skills (.agents/skills; Claude: .claude/skills)
- akra-deliver: ...   (스킬마다 한 줄: 언제 쓰는가)

## Commands
<빌드, 관련 시험, 경계 검사, 로컬 gate, diff 검사: 줄마다 명령 하나>

## Must and never
<검사가 잡지 못하는 규칙만: worktree, Codex 턴 금지, RefinedStone, PR 바로 Ready, 한국어 리뷰 ...>
```

지금 줄의 갈 곳 (예):

| 지금 줄 | 갈 곳 |
| --- | --- |
| Dev after-merge, Confirm Main, Promote Prerelease 의 세부 | `docs/reference/ci-branch-strategy.md` 링크 한 줄 |
| 새 기획의 `## 사용자 화면` 규칙 | `docs/plan/AGENTS.md`. `Dev Gate` 의 `check-plan-screens.mjs` 가 강제한다 |
| 의존 방향 `adapter/inbound -> core or application -> domain` | 한 줄 + "`tests/architecture_boundaries.rs` 가 강제" |
| cleanup helper 의 세부 | `akra-deliver` 스킬 |
| `docs/agent/README.md` 의 링크 | Map 표 |

## 6. 저장소 스킬

### 6.1 위치와 연결

- 원본은 `.agents/skills/<이름>/` 이다. Codex 를 비롯한 대부분의 도구가 이 폴더를 읽는다 [S7], [S20].
- Claude Code 는 `.claude/skills/` 만 읽는다. `.claude/skills/<이름>` 을 원본 폴더로 가는 symlink 로 둔다 (Q-46-1).
- 문서 검사기가 두 목록이 1:1 인지 본다 (§7.1 D5).
- 제품 스킬 (`assets/app-server/skills/`, `hub-skills/`) 과 이름이 겹치지 않는다. 제품 스킬은 사용자의 Codex 턴에 들어가고,
  개발 스킬은 이 저장소를 고치는 에이전트가 쓴다.

### 6.2 스킬 쓰는 규칙

- 이름은 `akra-<낱말>` 이고 폴더 이름과 같다. 표준의 이름 규칙 (소문자, 숫자, `-`, 64 자 이하) 을 따른다 [S11].
- frontmatter 는 표준 칸 (`name`, `description`) 만 쓴다. 도구 전용 칸 (Claude 의 `disable-model-invocation` 등) 은 다른
  도구에서 오류가 될 수 있으므로 쓰지 않는다.
- `description` 은 언제 쓰는지와 언제 쓰지 않는지를 한두 문장으로 쓴다. Codex 0.176.0 부터는 목록에 설명이 빠지므로 이름도
  뜻을 말해야 한다.
- 본문은 100 줄 이하를 목표로 한다 (표준 상한 500 줄). 첫 부분에 가장 중요한 규칙을 둔다 (문맥 압축 뒤에 앞부분만 남을 수
  있다).
- 단계는 실행할 명령으로 쓴다. 판단이 필요한 곳만 글로 쓴다.
- 스킬 수는 5 개 이하에서 시작한다. 더할 때는 반복된 실제 실수를 근거로 쓴다 (R2, R7). 스킬을 모델이 만들게 두지 않는다
  (§2.4).
- 지도의 스킬 색인에 한 줄을 더한다 (R5). 문서 검사기가 색인과 폴더를 비교한다 (§7.1 D6).

### 6.3 첫 스킬

| 스킬 | 언제 | 결정적 스크립트 | 근거 |
| --- | --- | --- | --- |
| `akra-deliver` | 변경을 PR 로 내고, 리뷰를 읽고 답하고, 머지하고, 정리할 때 | 있음: `scripts/gh-akra.sh`, `scripts/cleanup_merged_worktrees.sh`. 새: `pr-review-state.mjs` (읽기만): PR 의 대화 댓글, 리뷰, 코드 줄 댓글, 해결되지 않은 스레드 id 를 작성자로 거르지 않고 JSON 으로 낸다. 새: `pr-open` 단계: 제목·본문 파일과 `--base dev` 로 `gh-akra.sh pr create` 를 부르고, push 한 head 와 PR 의 `headRefOid` 가 같은지 본다 | 리뷰를 놓친 사례 #2665, #3383. 기본 `gh` 신원 댓글 #3156. push 실패를 놓친 머지 #2740 |
| `akra-boundaries` | 층, 소유 구조, 공개 API 를 바꿀 때 | 있음: `cargo test --locked --test architecture_boundaries --test kernel_headless_boundaries`, `node scripts/check_crate_boundaries.mjs`. 새: 셋을 차례로 돌고 결과를 JSON 으로 모으는 `check-boundaries.sh`. 스킬 본문에 자주 나는 실패와 고치는 방법의 표 (예: 새 공개 메서드는 `expected_facade_api` 에 더함) | `cargo test --lib` 만 돌려 구조 시험을 빠뜨리고 CI 가 실패한 사례 (Q2-2) |
| `akra-gateway-probe` | 모델 턴 없이 실제 Gateway 와 저장소 커널을 확인할 때 | 새: `gateway-probe.mjs`. 짧은 임시 `AKRA_HOME` (`/tmp/ak.XXXX` 의 실제 경로), Gateway 기동, `listening` 대기, `akra/kernel/attach` 뒤 `akra/kernel/query`, 결과 JSON, 끝나면 Gateway 를 끄고 폴더를 지운다 | 긴 임시 경로에서 broker 가 끝나고, symlink 경로에서 Gateway 가 뜨지 않았다 (2026-12-08 실측) |

사용자가 예로 든 "경계 검사를 스킬 안의 shell 로" 는 `akra-boundaries` 이다. 시험 코드는 그대로 두고, 스킬은 어떤 검사를 어떤
순서로 돌리는지와 실패마다 무엇을 고치는지를 정한다. 검사 자체의 판단은 시험과 스크립트가 한다.

## 7. 결정적 검사

### 7.1 문서 검사기 `scripts/agent/check-agent-docs.mjs`

Node 기본 모듈만 쓴다. `Dev Gate` 가 base 의 사본으로 PR 의 파일을 검사한다 (`check-plan-screens.mjs` 와 같은 방식). 그래서
검사기를 더하는 PR 자신은 검사되지 않고, 머지한 뒤의 PR 부터 검사된다.

| id | 검사 | 실패 메시지의 예 |
| --- | --- | --- |
| D1 | 루트 `AGENTS.md` 는 100 줄 이하. 모든 `AGENTS.md` 의 합은 24 KiB 이하 (Codex 기본 32 KiB 안의 여유) | `AGENTS.md has 131 lines (limit 100). Move task detail to a nested AGENTS.md, a skill, or docs/reference/, and keep a one-line pointer.` |
| D2 | `AGENTS.md` 가 있는 폴더마다 `CLAUDE.md` 가 있고, 그 내용은 `@AGENTS.md` 한 줄이다 | `desktop/AGENTS.md has no desktop/CLAUDE.md. Create it with the single line @AGENTS.md.` |
| D3 | 지도 파일 (`AGENTS.md`, `SKILL.md`, `docs/README.md`, `docs/plan/README.md`) 의 상대 링크와 백틱 안 저장소 경로가 있는 파일을 가리킨다 | `AGENTS.md:12 links docs/agent/README.md, which does not exist. Fix the path or remove the line.` |
| D4 | `.agents/skills/*/SKILL.md`: `name` = 폴더 이름, 표준 이름 규칙, `description` 1–1024 자, 본문 500 줄 이하, 본문이 쓰는 `scripts/...` 경로가 있다 | |
| D5 | `.claude/skills/<이름>` 과 `.agents/skills/<이름>` 이 1:1 이고 symlink 대상이 맞다 | |
| D6 | 루트 `AGENTS.md` 의 스킬 색인이 `.agents/skills/` 의 목록과 같다 | |
| D7 | 기획 머리말의 상태가 닫힌 목록에 있다 (§8). 처음에는 46 부터, H6 뒤에는 모든 기획 | |
| D8 | `docs/plan/README.md` 의 생성 목록이 최신이다. `--write` 로 다시 만든다 | `docs/plan/README.md is stale. Run node scripts/agent/check-agent-docs.mjs --write and commit the result.` |

### 7.2 검사 실패 메시지에 고치는 방법

- `tests/architecture_boundaries.rs` 의 `BoundaryRule` 에 `fix` (한 문장) 를 더한다. `format_violations` 는 위반 아래에
  `fix:` 줄과 문서 절 (`docs/reference/architecture.md#...`) 을 낸다.
- 처음 대상은 `assert_no_forbidden_references` 를 쓰는 규칙 20 개이다. 나머지 시험은 실제로 실패가 났을 때 하나씩 고친다 (R7).
- 같은 형식을 `check_crate_boundaries.mjs`, `check-plan-screens.mjs`, `check-agent-docs.mjs` 에 쓴다:
  `<무엇이> <어디서>. Fix: <한 문장>. See <문서#절>.`

### 7.3 hooks 가드 (Q-46-3)

- 스크립트 하나 (`scripts/agent/guard-tool-use.mjs`) 가 stdin 의 JSON 을 읽고, 막을 때 종료 코드 2 와 stderr 의 고치는 방법을
  낸다. Claude 는 `.claude/settings.json` 의 `PreToolUse` (`"$CLAUDE_PROJECT_DIR"` 기준 경로), Codex 는 `.codex/hooks.json` 의
  `PreToolUse` 가 부른다. Codex 는 명령을 세션의 cwd 에서 돌리므로 git root 기준 경로로 부른다 [S7].
- 입력: 셸 명령은 두 도구 모두 `tool_input.command` 이다. 파일 편집은 Claude 가 `Edit`, `Write` 의 `tool_input.file_path`, Codex 가
  `apply_patch` 의 `tool_input.command` (patch 글의 `*** Update File:` 등 줄) 이다.
- 막는 것:
  - 신원이 맞지 않는 GitHub 쓰기: `gh pr create|merge|comment|review|edit|close`, `gh issue create|comment|edit|close`, 쓰는
    `gh api` (`-X POST|PATCH|PUT|DELETE`, `-f`·`-F` 가 있는 호출, `graphql` 의 `mutation`). 가드는 실행 경로가 아니라 신원을 본다:
    활성 `gh` 의 로그인 (`gh api user --jq .login`) 이 `git config --get akra.githubLogin` 과 같으면 허용한다. 다르거나 확인하지
    못하면 막고 `bash scripts/gh-akra.sh ...` 를 쓰라고 말한다. 그래서 Windows 에서 네이티브 `gh` 가 RefinedStone 이면 지금의
    Windows 경로 ([개발 안내](../reference/development.md#github-identity)) 가 그대로 돈다. `scripts/gh-akra.sh` 를 거치는 명령과
    읽는 `gh` 는 막지 않는다.
  - `main`, `prerelease`, `dev` 로 가는 `git push`. 메시지: `Push a branch and open a PR to dev.`
  - 생성 파일의 편집: `desktop/src/shared/protocol/generated/`, `desktop/src/shared/kernel-protocol/generated/`,
    `assets/app-server/hub-skills/akra-kernel/SKILL.md`, `schema/akra-kernel-spec.json`. 메시지는 다시 만드는 명령을 말한다.
- 시험은 허용과 거절의 표이다. 신원 확인은 함수로 바꿔 넣어서 POSIX 와 Windows 의 두 경우 (기본 `gh` 가 다른 계정, 네이티브
  `gh` 가 RefinedStone) 를 모두 본다.
- `.gitignore` 의 `.codex` 를 `.codex/*` 와 `!.codex/hooks.json` 으로 바꾼다.
- Codex 는 hook 마다 해시로 신뢰한다. 사람이 `/hooks` 에서 한 번 승인해야 돈다. linked worktree 에서는 메인 checkout 의 같은 폴더
  에서도 hook 을 읽는다 [S7].
- 가드는 실수를 막는 장치이고 보안 경계가 아니다. 셸 문자열 검사이므로 돌아갈 수 있다.
- Stop hook (작업이 끝날 때 `git diff --check` 등) 은 넣지 않는다. `Dev Gate` 가 이미 본다.

## 8. 기획 상태와 목록

- 머리말 첫 줄의 꼴: `상태: **<값>**. <자유 글> · 기준일: YYYY-MM-DD (Asia/Seoul) · ...`. 지금 대부분의 기획이 이 꼴이다.
- `<값>` 의 닫힌 목록: `제안`, `설계 중`, `구현 중`, `부분 구현`, `완료`, `결정됨`, `조사 기록`, `중단`.
- 옛 기획의 값 (`Proposed`, `implemented`, `Approved architecture change, 구현 중` 등) 은 조각 H6 에서 스크립트로 바꾸고, 사람이
  차이를 본다.
- `docs/plan/README.md` 는 생성한다: 번호, 제목, 상태, 기준일의 표. `docs/README.md` 와 `docs/ko/docs-map.md` 의 기획 긴 목록은
  이 파일로 가는 링크 하나로 바꾼다. 손으로 쓰는 목록이 둘에서 0 이 된다.
- 폴더를 `active/`, `completed/` 로 나누지 않는다 (§4.3).

## 9. 정리할 것

| 대상 | 참조하는 곳 (2026-12-18 확인) | 제안 |
| --- | --- | --- |
| `docs/agent/README.md` | `AGENTS.md` | H2 에서 지운다 |
| `.gemini/styleguide.md` | `README.md`, 시험 `native_validation_scripts.rs` (문구 10 개를 고정) | "`AGENTS.md` 를 따른다" 와 리뷰 언어, Rust 버전 줄만 남긴다. 시험을 같이 줄인다 |
| `.omo/` (63) | Desktop e2e 2 개, `docs/competitive/omo-native/`, R12 기획 | Q-46-4 |
| `graphify-out/` (6, 2026-07-30) | `quality-codeql.yml`, `ci-quality.md` | Q-46-4 |
| `docs/reviews/` (5) | `docs/reference/naming.md` | Q-46-4 |
| TUI 증거 `artifacts/` (48) | 시험 `repository_hygiene.rs` | Q-46-4. TUI 계약 문서와 시험은 은퇴 경로 문서 ([tui-r7](../validation/tui-r7-retired-paths.md)) 와 같이 정한다 |

## 10. 개인 메모리에서 저장소로 옮길 것

| 지금 Claude 개인 메모리에만 있는 것 | 옮길 곳 |
| --- | --- |
| PR 절차: `gh-akra.sh` 와 그 명령에만 주는 RefinedStone 토큰, `--base dev`, rebase 머지, 해결되지 않은 스레드가 머지를 막음, GraphQL 스레드 해결, 대화 댓글·리뷰·코드 줄 댓글을 모두 읽기, 머지 전 `headRefOid` 확인 | `akra-deliver` |
| 실제 Gateway 확인 (짧은 `AKRA_HOME`, 원시 WebSocket 조회, 숨긴 Desktop 창) | `akra-gateway-probe` |
| 구조 시험은 문자열을 본다: 새 공개 메서드는 `expected_facade_api`, `cargo test --lib` 는 구조 시험을 빠뜨림 | `akra-boundaries` |
| worktree 의 `desktop/node_modules` 를 메인 checkout 으로 링크하지 않는다 (`npm ci` 가 링크 너머를 지움) | `development.md` 의 Worktree Lane 한 줄 |
| macOS 에서 `TMPDIR` 의 `/var` symlink 때문에 실패하는 시험과 우회 | `development.md` 한 줄 |

옮긴 뒤 개인 메모리에는 저장소 경로만 남긴다 (H9). 사용자 취향, 계정 사정, 이 기계의 사정 (예: 전역 git 설정) 은 개인 메모리에
남긴다.

## 11. 조각과 견적

`Dev Gate` 는 base 사본의 검사기로 PR 의 파일을 본다. 그래서 검사 규칙을 켜는 조각은 그 규칙이 요구하는 파일과 같은 PR 에 둔다.
검사기의 시험 하나가 저장소 자신이 검사기를 통과하는지 본다. 그래서 head 의 검사기와 head 의 파일이 어긋나면 그 PR 의 Node
시험이 실패한다.

| 조각 | 내용 | 견적 | 검사 |
| --- | --- | --- | --- |
| H0 | 이 기획 | 끝 | `git diff --check`, `check-plan-screens.mjs` |
| H1 | 문서 검사기 D1–D6 과 시험 (저장소 자신이 통과하는가 포함), 지금 파일이 D2 를 통과하도록 `desktop/CLAUDE.md`. `Dev Gate` 에는 아직 연결하지 않는다 (base 에 검사기가 없다) | 0.5 일 | `node --test` |
| H2 | 루트 `AGENTS.md` 를 지도로 (§5, Q-46-5 의 검사 범위), `docs/plan/AGENTS.md` 와 `CLAUDE.md`, `docs/agent/README.md` 지움, `.gemini/styleguide.md` 와 그 시험 줄임, `development.md` 의 `node_modules` 줄 (§10; `TMPDIR` 줄은 지금도 맞는지 확인하지 못해 넣지 않았다), `Dev Gate` 에 검사기 단계 (이제 base 에 있다) | 0.5 일 | base 의 H1 검사기. Claude `/context` 로 하위 지시가 읽히는지 본다 |
| H3 | `akra-deliver` 스킬, `.claude/skills` 연결, 지도의 스킬 색인 한 줄, `pr-review-state.mjs` 와 시험 | 1 일 | base 검사기의 D4–D6. 열린 PR 하나에 읽기만으로 돌린다 |
| H4 | `akra-boundaries` 스킬과 연결과 색인, `check-boundaries.sh`, 경계 시험 메시지의 `fix` (규칙 20 개) | 0.5–1 일 | `cargo test --locked --test architecture_boundaries` |
| H5 | `akra-gateway-probe` 스킬과 연결과 색인, `gateway-probe.mjs` | 1 일 | 실제 Gateway, 모델 턴 없음 |
| H6 | 기획 상태 닫힌 목록, 옛 기획 머리말 변환, `docs/plan/README.md` 생성, 두 지도의 기획 목록을 링크로, 검사기의 D7 과 D8 | 0.5–1 일 | 검사기 시험 (D7·D8 은 머지 뒤 base 에서 켜진다) |
| H7 | hooks 가드 (§7.3) | 0.5 일 | 허용과 거절의 표 시험, 두 플랫폼의 신원 경우 |
| H8 | 낡은 자료 정리 (Q-46-4) | 0.5 일 | 참조하는 시험과 workflow |
| H9 | 개인 메모리 정리: 옮긴 항목을 저장소 경로로 바꾼다 | 0.1 일 | 저장소 밖 |

순서: H1 → H2 → H3 → H4 → H5 → H6 → H7 → H8 → H9. H3–H5 는 모두 지도의 스킬 색인을 고치므로 차례로 머지한다.

## 12. 위험

| 위험 | 대응 |
| --- | --- |
| 검사기의 오탐이 모든 PR 을 막는다 | 처음에는 D1–D6 만. 기획 (D7) 은 H6 부터. 저장소 자신이 통과하는지 시험이 본다. 고친 검사기는 머지 뒤에 효과가 있으므로 오탐을 찾으면 바로 작은 PR 로 고친다 |
| 지도를 줄이면 Codex 가 전에 따르던 세부를 놓친다 | 지우는 줄은 검사가 강제하거나 다른 곳으로 옮긴 줄만이다. 옮길 곳이 없으면 남긴다 |
| 스킬의 자동 호출이 불안정하다 (53%, Codex 0.176 의 설명 없는 목록) | 지도의 스킬 색인 (R5). 사람이 이름으로 부를 수 있다 |
| Windows checkout 에서 symlink 가 글 파일이 된다 | 사람 개발 기계는 macOS 이다. Windows CI 는 스킬을 쓰지 않는다. 문제가 되면 Q-46-1 C (복사 생성) 로 바꾼다 |
| hook 이 정상 명령을 막는다 | 시험 표. 막을 때 고치는 방법을 말한다. hook 을 끄는 방법을 스킬과 지도에 쓴다 |
| `AGENTS.md` 변경 PR 이 넓은 `Dev Gate` 를 돈다 (`globalPaths`) | H2 를 한 PR 로 묶는다. `globalPaths` 에서 빼는 것은 이 계획 밖 (제품의 Codex 턴이 `AGENTS.md` 를 읽는다) |

## 13. 결정

| id | 질문 | 고를 것 | 권장과 결정 |
| --- | --- | --- | --- |
| Q-46-1 | 스킬 원본의 위치 | A `.agents/skills` 원본 + `.claude/skills` symlink / B `.claude/skills` 원본 + `.agents/skills` symlink / C 두 곳에 복사 생성 + 같음 검사 | A: Codex, Copilot, Grok Build, Gemini CLI 가 공통으로 읽는다. Claude 는 연결 하나 **결정: A** (2026-12-18) |
| Q-46-2 | 결정적 스크립트의 위치 | A 모두 `scripts/agent/` / B 모두 스킬의 `scripts/` / C 섞음: CI 나 다른 스크립트도 쓰면 `scripts/agent/`, 그 스킬만 쓰면 스킬의 `scripts/` | C: 공유하는 검사는 사본이 하나이고, 스킬 전용 조립은 스킬과 같이 움직인다 **결정: C** (2026-12-18) |
| Q-46-3 | hooks | A 안 함 / B `PreToolUse` 가드만 (§7.3) / C 가드 + Stop 검사 | B: 실제 사고 (#3156) 를 결정적으로 막는다. Stop 검사는 `Dev Gate` 와 겹친다 **결정: B** (2026-12-18) |
| Q-46-4 | 낡은 자료 (§9) | A 참조를 고치고 지움 (git 기록에 남는다) / B `docs/archive/` 로 옮김 / C 그대로 | A **결정: A** (2026-12-18) |
| Q-46-5 | 로컬 검사 범위 | A `AGENTS.md` 를 "관련 시험과 경계 검사 먼저, `agent-plan.mjs --run` 은 PR 전에 사람이 원할 때" 로 바꿈 ([S5]: 안전한 로컬 시험에는 미리 허락을 주고, 시험을 재촉하는 지시는 줄인다) / B 지금대로 (`agent-plan.mjs --run`, Claude 만 전역 규칙) / C `agent-plan.mjs` 에 좁은 모드를 더함 (새 기획) | A: 두 도구가 같은 규칙을 따른다. `Dev Gate` 가 PR 에서 계속 본다 **결정: A** (2026-12-18) |

사람이 다섯 결정을 모두 권장안으로 골랐다 (2026-12-18, "결정필요안 전부 당신 권장레벨로 적용").

## 14. 출처

- [S1] OpenAI, "Harness engineering: leveraging Codex in an agent-first world", 2026-02-11, <https://openai.com/index/harness-engineering/>
- [S2] OpenAI, "Unrolling the Codex agent loop", 2026-01-23, <https://openai.com/index/unrolling-the-codex-agent-loop/>
- [S3] OpenAI, "Run long horizon tasks with Codex", 2026-02-23, <https://developers.openai.com/blog/run-long-horizon-tasks-with-codex>
- [S4] OpenAI, "Symphony", 2026-04-27, <https://openai.com/index/open-source-codex-orchestration-symphony/>
- [S5] OpenAI, "Rethinking skills and prompts for GPT-6 Astra", 2026-09-11, <https://developers.openai.com/blog/rethinking-skills-and-prompts-for-gpt-6-astra>
- [S6] `openai/codex` PR #49713 "Remove repository-local Codex guidance, skills, and environment config", 머지 2026-09-30 (GitHub API 로 확인)
- [S7] Codex 문서 (작성일 표시 없음, 2026-12-18 읽음): [AGENTS.md](https://learn.chatgpt.com/docs/agent-configuration/agents-md),
  [skills](https://learn.chatgpt.com/docs/build-skills), [hooks](https://learn.chatgpt.com/docs/hooks),
  [rules](https://learn.chatgpt.com/docs/agent-configuration/rules), [best practices](https://learn.chatgpt.com/guides/best-practices)
- [S8] Codex 기본 지시문 `codex-rs/protocol/src/prompts/base_instructions/default.md` (중첩 `AGENTS.md` 의 범위와 우선)
- [S9] Claude Code 문서: [memory](https://code.claude.com/docs/en/memory), [skills](https://code.claude.com/docs/en/skills),
  [hooks](https://code.claude.com/docs/en/hooks-guide), [best practices](https://code.claude.com/docs/en/best-practices)
- [S10] `anthropics/claude-code#31005` (`.agents/skills` 요청, 2026-03-05 열림)
- [S11] Agent Skills: [spec](https://agentskills.io/specification), [client guide](https://agentskills.io/client-implementation/adding-skills-support),
  [scripts](https://agentskills.io/skill-creation/using-scripts)
- [S12] Anthropic, "Donating Agent Skills to the Agentic AI Foundation", 2026-10-22, <https://www.anthropic.com/news/donating-agent-skills-to-the-agentic-ai-foundation>
- [S13] <https://agents.md/>, OpenAI "Agentic AI Foundation", 2025-12-09, <https://openai.com/index/agentic-ai-foundation/>
- [S14] Gloaguen et al., arXiv 2602.11988 (v3 2026-09-29), <https://arxiv.org/abs/2602.11988>
- [S15] Lulla et al., arXiv 2601.20404, <https://arxiv.org/abs/2601.20404>
- [S16] Vercel, "AGENTS.md outperforms skills in our agent evals", 2026-01-27, <https://vercel.com/blog/agents-md-outperforms-skills-in-our-agent-evals>
- [S17] SkillsBench arXiv 2602.12670, SWE-Skills-Bench arXiv 2603.15401, Song and Wei arXiv 2605.24050
- [S18] Mitchell Hashimoto, "My AI adoption journey", 2026-02-05, <https://mitchellh.com/writing/my-ai-adoption-journey>
- [S19] Birgitta Böckeler, "Harness engineering", 2026-04-02, <https://martinfowler.com/articles/harness-engineering.html>
- [S20] [Copilot skills](https://docs.github.com/en/copilot/concepts/agents/about-agent-skills), [Grok Build skills](https://docs.grok.com/build/agents-window/skills),
  [Gemini CLI skills](https://geminicli.com/docs/cli/skills/)
- [S21] OpenAI, "Maintaining software with the GPT-6 family", 2026-10-14, <https://developers.openai.com/blog/maintaining-software-with-the-gpt-6-family>
- [S22] OpenAI, "Production monitoring with Codex", 2026-11-24, <https://developers.openai.com/blog/production-monitoring-with-codex>

확인하지 않은 것:

- Claude Code 2.1.352 가 이 저장소에서 `desktop/AGENTS.md` 를 읽는지. 문서상 읽지 않는다. H2 에서 `/context` 로 본다.
- Claude Code 가 symlink 한 스킬 폴더를 따르는지. 이슈 댓글이 근거이다. H3 에서 본다.
- Codex hook 이 실제 세션에서 위 입력 모양으로 오는지. 문서 [S7] 기준이다. H7 에서 실측한다.
- Codex 0.176.0 이후 설명이 없는 스킬 목록이 자동 호출에 주는 영향.
- OpenAI 가 `openai/codex` 의 루트 `AGENTS.md` 와 스킬을 지운 이유.
- [S5], [S7] 의 대부분은 조사 에이전트가 읽었다. 이 문서의 작성자는 [S6], [S8], [S21], [S22], [S5] 의 `AGENTS.md` 절, [S7] 의
  hooks 입력 모양을 직접 다시 확인했다. 모든 OpenAI 링크가 열리고 제목이 맞는 것을 확인했다 (2026-12-18).
- `.agents/`, `.claude/`, `.codex/` 경로를 `Dev Gate` 의 범위 분류가 어떻게 다루는지. H1 에서 본다.

## 15. 사용자 화면

화면 없음: 문서, 스크립트, 에이전트 설정만 바꾼다. Desktop 화면과 core 동작은 바뀌지 않는다.
