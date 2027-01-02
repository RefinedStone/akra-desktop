import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";

// A required check that no job reports keeps every pull request blocked.
test("each check that the branch rules require is the name of one workflow job", () => {
  const rules = JSON.parse(readFileSync(new URL("./ci-branch-rules.json", import.meta.url), "utf8"));
  const required = rules.rulesets.flatMap(ruleset => ruleset.rules)
    .flatMap(rule => rule.parameters?.required_status_checks ?? []).map(check => check.context);
  assert.deepEqual([...required].sort(), ["CI Gate", "Dev Gate", "Post-Merge Gate"]);
  const workflows = new URL("../.github/workflows/", import.meta.url);
  const jobNames = readdirSync(workflows).filter(name => name.endsWith(".yml"))
    .flatMap(name => [...readFileSync(new URL(name, workflows), "utf8").matchAll(/^ {4}name: (.+)$/gm)])
    .map(match => match[1].trim());
  for (const context of required) assert.equal(jobNames.filter(name => name === context).length, 1, context);
});
