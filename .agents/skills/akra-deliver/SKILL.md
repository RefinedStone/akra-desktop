---
name: akra-deliver
description: Use when an Akra change is ready to leave the worktree - open its PR to dev, read and answer every review, merge, and clean up. Not for read-only diagnosis or for planning.
---

# Akra delivery

Most important rules:

- Every GitHub write goes through `gh-write.sh` (the repo-local login). A bare `gh` write posts as another account.
- Read every review signal before you merge: bots, people, and the `RefinedStone` deep review all count.
- Merge only when the PR head equals your local `HEAD`, `Dev Gate` passed, and no review thread is open.

`S=.agents/skills/akra-deliver/scripts`. Run the commands from the worktree root.

## 1. Commit and push

```bash
git diff --check                      # and cargo fmt --all when Rust changed
git commit                            # Conventional Commit subject, small commits
git push -u origin "$(git branch --show-current)"
```

## 2. Open the PR

Write the title and the body to new files from `mktemp`. The body uses the sections of
`.github/PULL_REQUEST_TEMPLATE.md`. Open the PR ready for review with its final title, never as Draft or `WIP`.

```bash
N=$(bash $S/gh-write.sh pr create --base dev --head "$(git branch --show-current)" --title-file "$T" --body-file "$B" | sed 's#.*/##')
test "$(git rev-parse HEAD)" = "$(gh pr view "$N" --json headRefOid --jq .headRefOid)"   # the push arrived
```

## 3. Wait for the gate

```bash
gh pr checks "$N" --watch --interval 30
```

When `Dev Gate` fails, read the failed job log (`gh run view <run> --log-failed`), fix the cause, and push again.

## 4. Read every review

```bash
node $S/pr-review-state.mjs "$N"                       # all signals as JSON
node $S/pr-review-state.mjs "$N" --since "<last push time>"   # only what is new
```

The JSON has `unresolved_threads` (with thread ids), `conversation`, `reviews`, and `line_comments`. A body that is
cut ends with `open the url`: open it before you decide. Automated reviews can arrive after `Dev Gate` passes;
read again before you merge.

For each finding, decide:

- Accept: fix it in a new commit, push, and go back to step 3.
- Reject: give the reason in a reply. Write replies in Korean, except code blocks.

```bash
bash $S/gh-write.sh review-reply --pr "$N" --comment-id <line comment id> --body-file "$R"   # line comment
bash $S/gh-write.sh pr comment "$N" --body-file "$R"                                           # conversation
bash $S/gh-write.sh api graphql -f query='mutation($id:ID!){resolveReviewThread(input:{threadId:$id}){thread{isResolved}}}' -F id=<thread id>
```

Record what you accepted and rejected in the PR body section `리뷰 대응`.

## 5. Merge

```bash
node $S/pr-review-state.mjs "$N"    # counts.unresolved_threads must be 0, and nothing new to answer
test "$(git rev-parse HEAD)" = "$(gh pr view "$N" --json headRefOid --jq .headRefOid)"
bash $S/gh-write.sh pr merge "$N" --rebase --match-head-commit "$(git rev-parse HEAD)"
```

Use `--squash` instead of `--rebase` when the commits are not each meaningful. Never push to `main`,
`prerelease`, or `dev` directly.

## 6. Clean up

From the integration checkout (not the feature worktree):

```bash
git fetch origin
bash scripts/cleanup_merged_worktrees.sh --branch <branch> --path <worktree> --apply
```

The helper accepts a rebase-merged branch when `git cherry origin/dev <branch>` shows no `+` line. Never use it for
`akra-agent/slot-*` runtime worktrees.

## When it fails

| Symptom | Fix |
| --- | --- |
| `gh-write: git config akra.githubLogin is not set` | Follow [GitHub identity](../../../docs/reference/development.md#github-identity). |
| `gh-akra.sh pr create` refuses the commit authors | Fix the commit author to the repo identity, then push again. |
| The PR head differs from `HEAD` | The push failed or someone pushed. Fetch, compare, and push again; do not merge. |
| Merge refused: review threads are open | Answer and resolve each thread from step 4. |
