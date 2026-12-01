#!/usr/bin/env node
// Run by a repository administrator during an explicit branch-policy migration.
// Normal CI never receives administration permission and never rewrites these rules.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const apply = process.argv.slice(2).includes('--apply');
if (process.argv.slice(2).some(arg => arg !== '--apply')) throw new Error('Usage: node scripts/configure-ci-branches.mjs [--apply]');
const manifest = JSON.parse(readFileSync(fileURLToPath(new URL('./ci-branch-rules.json', import.meta.url)), 'utf8'));
const repository = manifest.repository;
function api(method, endpoint, data) {
  const args = ['api', '--method', method, endpoint];
  if (data !== undefined) args.push('--input', '-');
  const raw = execFileSync('gh', args, { encoding: 'utf8', input: data === undefined ? undefined : JSON.stringify(data), stdio: ['pipe', 'pipe', 'pipe'] });
  return raw.trim() ? JSON.parse(raw) : null;
}
const current = api('GET', `repos/${repository}`);
if (current.full_name !== repository || current.default_branch !== manifest.defaultBranch) throw new Error('Unexpected repository or default branch; inspect before applying rules.');
if (apply && !current.permissions?.admin) throw new Error('Repository administration permission is required.');
if (apply) {
  const login = api('GET', 'user').login;
  const expected = execFileSync('git', ['config', '--get', 'akra.githubLogin'], { encoding: 'utf8' }).trim();
  if (login !== expected || login !== repository.split('/')[0]) throw new Error('Repository delivery identity does not match the authenticated administrator.');
  for (const branch of ['dev', 'main', 'prerelease']) api('GET', `repos/${repository}/git/ref/heads/${branch}`);
  const environment = api('GET', `repos/${repository}/environments/main-confirm`);
  if (!environment.deployment_branch_policy?.custom_branch_policies) throw new Error('main-confirm environment must restrict deployment branches.');
  const policies = api('GET', `repos/${repository}/environments/main-confirm/deployment-branch-policies`).branch_policies;
  if (policies.length !== 1 || policies[0].name !== 'prerelease' || policies[0].type !== 'branch') throw new Error('Only prerelease may access the main publisher environment.');
  const secrets = api('GET', `repos/${repository}/environments/main-confirm/secrets`).secrets;
  if (!secrets.some(secret => secret.name === 'MAIN_PUBLISH_DEPLOY_KEY')) throw new Error('The main publisher environment key is missing.');
  const keys = api('GET', `repos/${repository}/keys`);
  if (keys.filter(key => !key.read_only).length !== 1) throw new Error('Exactly one audited write deploy key is required for the publisher ruleset.');
}
const existing = api('GET', `repos/${repository}/rulesets?per_page=100`);
const receipt = [];
for (const ruleset of manifest.rulesets) {
  const matches = existing.filter(item => item.name === ruleset.name);
  if (matches.length > 1) throw new Error(`Duplicate ruleset name: ${ruleset.name}`);
  const match = matches[0];
  if (!apply) {
    receipt.push({ action: match ? 'update' : 'create', id: match?.id ?? null, ...ruleset });
    continue;
  }
  const result = api(match ? 'PUT' : 'POST', `repos/${repository}/rulesets${match ? '/' + match.id : ''}`, ruleset);
  receipt.push({ id: result.id, name: result.name, enforcement: result.enforcement, url: result._links?.html?.href });
}
if (apply) {
  // This GitHub setting controls PR creation as well as review approval. The workflows
  // create promotion PRs but contain no code that approves their own reviews.
  api('PUT', `repos/${repository}/actions/permissions/workflow`, { default_workflow_permissions: 'read', can_approve_pull_request_reviews: true });
  api('PATCH', `repos/${repository}`, { allow_merge_commit: true, allow_squash_merge: true, allow_rebase_merge: true });
}
console.log(JSON.stringify({ applied: apply, repository, defaultBranch: current.default_branch, rulesets: receipt }, null, 2));
