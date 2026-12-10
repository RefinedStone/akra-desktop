#!/usr/bin/env node
import { execFile } from "node:child_process";
import { pathToFileURL } from "node:url";
import { promisify } from "node:util";
import { summarizeWorkflow } from "./ci-performance.mjs";

const execute = promisify(execFile);
const pullFields = "number,url,author,baseRefName,headRefName,createdAt,updatedAt,closedAt,mergedAt,state";
const SEARCH_LIMIT = 1000;

async function readGithub(args) {
  const { stdout } = await execute("gh", args, { timeout: 45_000, maxBuffer: 32 * 1024 * 1024 });
  return JSON.parse(stdout);
}

function parseWindow(repo, start, end) {
  const fullTimestamp = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/;
  const validTime = (time) => fullTimestamp.test(time ?? "") && Number.isFinite(Date.parse(time))
    && new Date(time).toISOString() === `${time.slice(0, -1)}.000Z`;
  if (!/^[\w-]+\/[\w.-]+$/.test(repo ?? "") || !validTime(start) || !validTime(end) || start >= end) {
    throw new Error("usage: ci-quality-dependabot-report.mjs OWNER/REPO START_UTC END_UTC (YYYY-MM-DDTHH:mm:ssZ)");
  }
  const since = Date.parse(start);
  const until = Date.parse(end);
  return (date) => {
    const instant = Date.parse(date);
    return instant >= since && instant < until;
  };
}

export function associateWorkflowRun(run, pulls, repository) {
  const named = run.pull_requests ?? [];
  if (named.length) {
    const matches = pulls.filter((pull) => named.some((entry) => entry.number === pull.number));
    return matches.length === 1 ? matches[0] : undefined;
  }

  // Dependabot runs can have an empty pull_requests array. Their branch is in this repository.
  if (run.head_repository?.full_name?.toLowerCase() !== repository.toLowerCase()) return undefined;
  const created = Date.parse(run.created_at);
  const matches = pulls.filter((pull) => pull.headRefName === run.head_branch
    && created >= Date.parse(pull.createdAt) && (!pull.closedAt || created <= Date.parse(pull.closedAt)));
  return matches.length === 1 ? matches[0] : undefined;
}

async function readAttempts(api, run, pullNumber, read) {
  if (!Number.isSafeInteger(run.id) || !Number.isInteger(run.run_attempt) || run.run_attempt < 1) {
    throw new Error("Workflow run has no exact attempt identity");
  }
  const attempts = [];
  for (let attempt = 1; attempt <= run.run_attempt; attempt += 1) {
    const route = `${api}/actions/runs/${run.id}/attempts/${attempt}`;
    const [details, pages] = await Promise.all([
      attempt === run.run_attempt ? run : read(["api", route]),
      read(["api", `${route}/jobs?per_page=100`, "--paginate", "--slurp"]),
    ]);
    const jobs = pages.flatMap((page) => page.jobs);
    if (details.id !== run.id || details.run_attempt !== attempt || pages[0]?.total_count !== jobs.length
      || jobs.some((job) => job.run_id !== run.id || job.run_attempt !== attempt)
      || new Set(jobs.map((job) => job.id)).size !== jobs.length) {
      throw new Error(`Workflow jobs do not match run ${run.id} attempt ${attempt}`);
    }
    const metrics = summarizeWorkflow(details, jobs, { gateName: "Dev Gate" });
    const queue = (Date.parse(details.run_started_at) - Date.parse(details.created_at)) / 1000;
    attempts.push({
      pullNumber, runId: run.id, attempt, url: `${run.html_url}/attempts/${attempt}`, head: details.head_sha,
      status: details.status, conclusion: details.conclusion,
      queueSeconds: attempt === 1 && Number.isFinite(queue) && queue >= 0 ? queue : null,
      gateSeconds: metrics.gateSeconds,
      runnerSeconds: jobs.length > 0 && details.status === "completed" ? metrics.runnerSeconds : null,
    });
  }
  return attempts;
}

export async function collectDependabotReport(repo, start, end, { read = readGithub, now = new Date() } = {}) {
  const inWindow = parseWindow(repo, start, end);
  const api = `repos/${repo}`;
  const list = ["pr", "list", "-R", repo, "--author", "app/dependabot", "--limit", String(SEARCH_LIMIT), "--json", pullFields];
  const query = new URLSearchParams({ event: "pull_request", per_page: "100", created: `${start}..${end}` });
  const createdBeforeEnd = `created:<${end}`;
  const [recent, open, pages] = await Promise.all([
    read([...list, "--state", "all", "--search", `updated:>=${start} ${createdBeforeEnd}`]),
    read([...list, "--state", "open", "--search", createdBeforeEnd]),
    read(["api", `${api}/actions/workflows/dev-pr-checks.yml/runs?${query}`, "--paginate", "--slurp"]),
  ]);
  const runs = pages.flatMap((page) => page.workflow_runs);
  if (recent.length >= SEARCH_LIMIT || open.length >= SEARCH_LIMIT || runs.length >= SEARCH_LIMIT || pages[0]?.total_count !== runs.length
    || new Set(runs.map((run) => run.id)).size !== runs.length) throw new Error("GitHub listing is incomplete; use a shorter observation window");

  const pulls = [...new Map([...recent, ...open].map((pull) => [pull.number, pull])).values()];
  if (pulls.some((pull) => !pull.author?.is_bot || pull.author.login !== "app/dependabot")) {
    throw new Error("Pull request listing included a non-Dependabot author");
  }
  const created = pulls.filter((pull) => inWindow(pull.createdAt));
  const attempts = [];
  const unmatchedBotRunIds = [];
  for (const run of runs.filter((row) => inWindow(row.created_at))) {
    const pull = associateWorkflowRun(run, pulls, repo);
    if (pull) attempts.push(...await readAttempts(api, run, pull.number, read));
    else if (run.actor?.login === "dependabot[bot]") unmatchedBotRunIds.push(run.id);
  }

  return {
    repo, start, end, observedAt: now.toISOString(), periodComplete: now.getTime() >= Date.parse(end),
    workflow: "Dev PR Checks",
    totals: {
      created: created.length,
      updatedAfterOpening: pulls.filter((pull) => inWindow(pull.updatedAt) && pull.updatedAt !== pull.createdAt).length,
      merged: pulls.filter((pull) => inWindow(pull.mergedAt)).length,
      closedWithoutMerge: pulls.filter((pull) => inWindow(pull.closedAt) && !pull.mergedAt).length,
      openAtObservation: open.length,
      createdOutsideDev: created.filter((pull) => pull.baseRefName !== "dev").length,
      runnerSeconds: attempts.reduce((total, row) => total + (row.runnerSeconds ?? 0), 0),
      unmeasuredAttempts: attempts.filter((row) => row.runnerSeconds === null).length,
    },
    pulls: pulls.filter((pull) => inWindow(pull.createdAt) || inWindow(pull.updatedAt)
      || inWindow(pull.closedAt) || pull.state === "OPEN" || attempts.some((row) => row.pullNumber === pull.number)),
    attempts,
    unmatchedBotRunIds,
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const report = await collectDependabotReport(...process.argv.slice(2, 5));
    console.log(JSON.stringify(report, null, 2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
