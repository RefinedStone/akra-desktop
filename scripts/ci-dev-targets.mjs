import assert from 'node:assert/strict';
import { compareContractInventory } from './ci-contract-targets.mjs';

const identity = target => JSON.stringify([target.package, target.kind, target.name,
  target.srcPath, target.requiredFeatures]);
const integrations = packages => packages.flatMap(pkg => pkg.targets
  .filter(t => t.kind === 'test' && t.test)
  .map(target => ({ ...target, package: pkg.name })));
const byIdentity = targets => new Map(targets.map(t => [identity(t), t]));

// A transfer is a reviewed, staged contract from the *trusted* policy, never a hint
// read from the candidate checkout. Plain git similarity does not prove coverage.
function transfers(rules, available) {
  const result = new Map(), destinations = new Set();
  assert(Array.isArray(rules), 'integrationTransfers array required');
  for (const { from, to, cases } of rules) {
    assert(from.kind === 'test' && to.kind === 'test' && identity(from) !== identity(to),
      'distinct integration selectors required');
    assert(!result.has(identity(from)) && !destinations.has(identity(to)) &&
      !result.has(identity(to)) && !destinations.has(identity(from)), 'integration transfer collision');
    assert(Array.isArray(cases) && cases.length && cases.every(c =>
      typeof c.before === 'string' && c.before && typeof c.after === 'string' && c.after &&
      typeof c.ignored === 'boolean'), 'replacement case inventory required');
    assert(cases.some(c => !c.ignored), 'replacement requires a runnable case');
    assert(new Set(cases.map(c => c.before)).size === cases.length &&
      new Set(cases.map(c => c.after)).size === cases.length, 'replacement cases must be one-to-one');
    const target = available.get(identity(to));
    assert(available.has(identity(from)) || target, 'neither side of registered transfer exists');
    result.set(identity(from), { from, target, cases });
    destinations.add(identity(to));
  }
  return result;
}

export function verifyReplacement(transfer, inventory, ignored) {
  const { from, target, cases } = transfer;
  const item = (t, name, skip) => ({ package: t.package, target: t, name, ignored: skip });
  const before = cases.map(c => item(from, c.before, c.ignored));
  if (!target) {
    // The trusted rule has landed, but the old target is still present. The
    // reviewed inventory must cover every case before the move is accepted.
    compareContractInventory(before, inventory.map(name => item(from, name, ignored.includes(name))));
    return;
  }
  const after = inventory.map(name => item(target, name, ignored.includes(name)));
  const mapping = cases.map((c, i) => ({ from: before[i], to: item(target, c.after, c.ignored) }));
  // A replacement may already contain unrelated cases. All registered cases must
  // still be present once, with the same ignored state.
  const registered = new Set(cases.map(c => c.after));
  compareContractInventory(before, after.filter(c => registered.has(c.name)), mapping);
}

export function integrationPlan({ base, head, policy, files, stage, bootstrap, rootRequired, unitPackages }) {
  const before = byIdentity(integrations(base)), available = byIdentity(integrations(head));
  const moves = transfers(policy.integrationTransfers, available);
  const sources = new Set([...before.values(), ...available.values()].map(t => t.srcPath));
  const selected = new Map();
  function add(target, transfer) {
    const key = identity(target);
    if (!selected.has(key) || transfer) selected.set(key, { ...target, ...(transfer ? { transfer } : {}) });
  }
  for (const [key, previous] of before) {
    if (available.has(key)) continue;
    const move = moves.get(key);
    assert(move?.target, 'missing trusted replacement for ' + previous.package + '/' + previous.name);
    add(move.target, move);
  }
  for (const name of policy.rootAfterIntegrationTargets) {
    const matches = [...available.values()].filter(t => t.package === policy.rootPackage && t.name === name);
    const moved = [...moves.values()].filter(m => m.from.package === policy.rootPackage &&
      m.from.name === name && !available.has(identity(m.from)));
    const contracts = byIdentity([...matches, ...moved.map(m => m.target)]);
    assert(contracts.size === 1, 'required integration missing or ambiguous: ' + name);
    if (stage === 'after' && rootRequired) add(matches[0] ?? moved[0].target, moved[0]);
  }

  for (const [key, target] of available) {
    const pkg = head.find(p => p.name === target.package);
    const testsDir = (pkg.dir === '.' ? '' : pkg.dir + '/') + 'tests/';
    const sharedInput = files.some(file => file.startsWith(testsDir) && !sources.has(file));
    if (bootstrap || !before.has(key) || files.includes(target.srcPath) || sharedInput ||
      unitPackages.includes(target.package)) add(target);
  }
  // Recheck replacements on bootstrap as well: the baseline checkout then equals HEAD.
  for (const [key, move] of moves) {
    if (available.has(key)) {
      if (selected.has(key)) add(available.get(key), { from:move.from, cases:move.cases });
    } else if (bootstrap || selected.has(identity(move.target))) add(move.target, move);
  }
  return [...selected.keys()].sort().map(key => selected.get(key));
}
