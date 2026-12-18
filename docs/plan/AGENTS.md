# Plan Writing Guide

Plans describe proposed work; they are not implementation truth. Write them in Korean, in short sentences with
one instruction each.

- File name: `docs/plan/<number>-<name>.md` with the next free number. Slice documents of a plan use
  `<number>-<slice>-<name>.md`.
- First lines: `# <number>. <title>`, then the status line
  `상태: **<value>**. <free text> · 기준일: YYYY-MM-DD (Asia/Seoul) · 기준 커밋: <sha> (origin/dev) ·`.
  Values: `제안`, `설계 중`, `구현 중`, `부분 구현`, `완료`, `결정됨`, `조사 기록`, `중단`. Put other words after the
  bold value. The checker reads the first 20 lines.
- Plans from 45 on carry a `## 사용자 화면` section: `화면 없음: <reason>`, or a screen scenario under
  `desktop/scenarios/` with UI variants that a person picks (`고른 시안`, `고른 근거`) and a `### core 범위` table.
  `Dev Gate` runs `desktop/scripts/check-plan-screens.mjs` and fails until then
  ([screen scenarios](../reference/development.md#desktop-screen-scenarios)).
- Give each open question an id `Q-<number>-<n>` in a decision section. A person picks; record the pick and date.
- After you add a plan or change its title, status, or date, run `node scripts/agent/check-agent-docs.mjs --write`.
  It rewrites the generated [plan list](README.md). `Dev Gate` fails while the list is stale.
- Update the status line in the PR that ships a slice.
