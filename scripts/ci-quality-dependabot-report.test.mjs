import assert from "node:assert/strict";
import { test } from "node:test";
import { associateWorkflowRun, collectDependabotReport } from "./ci-quality-dependabot-report.mjs";

const repo = "Owner/Repo";
const start = "2026-12-08T00:00:00Z";
const end = "2026-12-22T00:00:00Z";
const bot = { login: "app/dependabot", is_bot: true };
const pull = {
  number: 12, author: bot, state: "MERGED", baseRefName: "dev", headRefName: "dependabot/npm_and_yarn/dev/package-2",
  createdAt: start, updatedAt: "2026-12-10T00:00:00Z", closedAt: "2026-12-10T00:00:00Z", mergedAt: "2026-12-10T00:00:00Z",
};
const run = {
  id: 51, actor: { login: "dependabot[bot]" }, head_repository: { full_name: repo }, head_branch: pull.headRefName,
  created_at: "2026-12-08T00:00:01Z", run_started_at: "2026-12-08T00:00:03Z", head_sha: "1".repeat(40),
  run_attempt: 1, html_url: `https://github.com/${repo}/actions/runs/51`, status: "completed", conclusion: "success",
};

test("attributes empty PR lists only by repository, exact branch, and lifetime", () => {
  assert.equal(associateWorkflowRun(run, [pull], repo), pull);
  assert.equal(associateWorkflowRun({ ...run, head_repository: { full_name: "Other/Repo" } }, [pull], repo), undefined);
  assert.equal(associateWorkflowRun({ ...run, created_at: end }, [pull], repo), undefined);
  assert.equal(associateWorkflowRun(run, [pull, { ...pull, number: 13 }], repo), undefined);
  assert.equal(associateWorkflowRun({ ...run, pull_requests: [{ number: 99 }] }, [pull], repo), undefined);
  assert.equal(associateWorkflowRun({ ...run, pull_requests: [{ number: 12 }], head_branch: "different" }, [pull], repo), pull);
});

function fixture({ wrongAttempt = false } = {}) {
  return async ([command, route, ...args]) => {
    if (command === "pr") {
      assert.ok(args[args.indexOf("--search") + 1].endsWith(`created:<${end}`));
      return args.includes("open")
        ? [{ ...pull, number: 15, headRefName: "dependabot/cargo/dev/package-2", state: "OPEN",
          createdAt: "2026-12-06T00:00:00Z", updatedAt: "2026-12-06T00:00:00Z", closedAt: null, mergedAt: null }]
        : [pull];
    }
    if (route.includes("/workflows/")) return [{
      total_count: 3,
      workflow_runs: [
        { ...run, run_attempt: 2, run_started_at: "2026-12-08T00:00:04Z" },
        { ...run, id: 52, head_branch: "unknown" },
        { ...run, id: 53, created_at: end },
      ],
    }];
    if (route.endsWith("/attempts/1")) return { ...run, conclusion: "failure" };
    const attempt = route.includes("attempts/1") ? 1 : 2;
    return [{ total_count: 1, jobs: [{
      id: 100 + attempt, run_id: 51, run_attempt: wrongAttempt ? 0 : attempt, name: "Dev Gate", status: "completed",
      started_at: "2026-12-08T00:00:04Z", completed_at: "2026-12-08T00:00:14Z", conclusion: attempt === 1 ? "failure" : "success",
    }] }];
  };
}

test("counts failed and successful attempts without conflating retry queue time", async () => {
  const report = await collectDependabotReport(repo, start, end, { read: fixture(), now: new Date(start) });
  assert.deepEqual(report.totals, {
    created: 1, updatedAfterOpening: 1, merged: 1, closedWithoutMerge: 0, openAtObservation: 1,
    createdOutsideDev: 0, runnerSeconds: 20, unmeasuredAttempts: 0,
  });
  assert.equal(report.periodComplete, false);
  assert.deepEqual(report.attempts.map(({ attempt, queueSeconds, gateSeconds }) => [attempt, queueSeconds, gateSeconds]),
    [[1, 2, null], [2, null, 10]]);
  assert.deepEqual(report.unmatchedBotRunIds, [52]);
});

test("rejects an attempt with jobs from another attempt and a saturated PR listing", async () => {
  await assert.rejects(collectDependabotReport(repo, start, end, { read: fixture({ wrongAttempt: true }) }), /jobs do not match/);
  const original = fixture();
  const read = (args) => args.includes("--search") ? Array(1000).fill(pull) : original(args);
  await assert.rejects(collectDependabotReport(repo, start, end, { read }), /listing is incomplete/);
});
