// 기본 E2E 목록은 발견된 파일에서 만들며 수동 시험만 명시적으로 제외한다.
export const MANUAL_E2E_SPECS = new Map([
  ["browserAutomation.mjs", "opens a visible Electron window (show: true)"],
  ["agentUi.mjs", "needs AKRA_GATEWAY_BIN to point to a built native gateway (the broker)"],
  ["agent-composer.mjs", "needs AKRA_GATEWAY_BIN to point to a built native gateway (the broker)"],
  ["agent-elements.mjs", "needs AKRA_GATEWAY_BIN to point to a built native gateway (the broker)"],
  ["agent-fill.mjs", "needs AKRA_GATEWAY_BIN to point to a built native gateway (the broker)"],
  ["agent-events.mjs", "needs AKRA_GATEWAY_BIN to point to a built native gateway (the broker)"],
  ["agent-invoke.mjs", "needs AKRA_GATEWAY_BIN to point to a built native gateway (the broker)"],
  ["agent-review-feedback.mjs", "needs AKRA_GATEWAY_BIN to point to a built native gateway (the broker)"],
  ["agent-browser-graph.mjs", "needs AKRA_GATEWAY_BIN to point to a built native gateway (the broker)"],
  ["browserBridge.mjs", "needs AKRA_GATEWAY_BIN to point to a built native gateway"],
  ["desktop-agent-pairing.mjs", "needs Windows or macOS and AKRA_GATEWAY_BIN to point to a built native gateway"],
  ["chatgpt-shim-g2-plumbing.mjs", "needs AKRA_GATEWAY_BIN with the plan 37 B1 shim driver; no running Gateway for this user"],
  ["chatgpt-shim-gate0.mjs", "A1 archival gate only; Windows; AKRA_GATE0_A1=1 and A1 Gateway binary; no running Gateway for this user"],
  ["storage-service-roundtrip.mjs", "needs AKRA_STORAGE_FIXTURE_BIN and AKRA_STORAGE_CLI_FIXTURE_BIN to point to the compiled bridge and CLI Rust library test executables"],
  ["akra-many-projects.mjs", "needs AKRA_GATEWAY_BIN, the akra_ade test executable in AKRA_WORK_GATEWAY_BIN and AKRA_CODEX_ENTRY; uses synthetic repositories and fake external services"],
  ["akra-context-gateway.mjs", "needs AKRA_GATEWAY_BIN to point to a built native gateway and AKRA_CODEX_ENTRY; uses a disposable synthetic home and a fake bot"],
  ["thread-fork-native.mjs", "needs AKRA_CODEX_ENTRY; uses two real app-servers and a disposable synthetic CODEX_HOME"],
  ["thread-fork-gateway.mjs", "needs Windows Electron, WSL, and a built Linux production Gateway"],
  ["workspace-native.mjs", "runs with Bun; needs AKRA_CODEX_ENTRY and AKRA_WORKSPACE_FIXTURE_BIN"],
]);

export function defaultE2eSpecs(fileNames) {
  return fileNames.filter((name) => name.endsWith(".mjs") && !MANUAL_E2E_SPECS.has(name)).sort();
}

export function parseE2eShard(value = "1/1") {
  const match = /^(\d+)\/(\d+)$/.exec(value);
  const index = Number(match?.[1]);
  const total = Number(match?.[2]);
  if (!Number.isSafeInteger(index) || !Number.isSafeInteger(total) || index < 1 || index > total) {
    throw new Error(`e2e: invalid shard "${value}"; expected 1-based index/total`);
  }
  return { index, total };
}

/** 모든 시험을 정확히 한 shard에 넣는다. 시간 표본이 없으면 같은 가중치로 분배한다. */
export function partitionE2eSpecs(specs, total, durationsMs = {}) {
  if (!Number.isSafeInteger(total) || total < 1 || total > specs.length) {
    throw new Error("e2e: shard count must be between 1 and the number of specs");
  }
  if (new Set(specs).size !== specs.length) throw new Error("e2e: duplicate specs");
  for (const [name, duration] of Object.entries(durationsMs)) {
    if (!Number.isFinite(duration) || duration <= 0) throw new Error(`e2e: invalid duration for ${name}`);
  }
  const samples = Object.values(durationsMs).sort((a, b) => a - b);
  const fallback = samples.length ? samples[Math.floor(samples.length / 2)] : 1;
  const weight = (name) => durationsMs[name] ?? fallback;
  const shards = Array.from({ length: total }, () => ({ specs: [], duration: 0 }));
  for (const spec of [...specs].sort((a, b) => weight(b) - weight(a) || (a < b ? -1 : a > b ? 1 : 0))) {
    const shard = shards.reduce((best, item) => item.duration < best.duration ? item : best);
    shard.specs.push(spec);
    shard.duration += weight(spec);
  }
  return shards.map(({ specs: assigned }) => assigned.sort());
}
