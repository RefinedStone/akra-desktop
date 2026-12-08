// Bounded, message-free evidence from CodeQL's pre-upload SARIF (#3095).
import { createHash } from "node:crypto";
import { closeSync, constants, fstatSync, lstatSync, openSync, opendirSync, readSync } from "node:fs";
import { join } from "node:path";

export const SARIF_LIMITS = Object.freeze({
  files: 4, fileBytes: 16 * 1024 * 1024, totalBytes: 32 * 1024 * 1024,
  runs: 8, invocations: 16, artifactsAndResults: 100_000,
  notificationsAndDescriptors: 50_000, metrics: 128, locations: 200,
  groups: 256, recordBytes: 256 * 1024, directoryEntries: 256,
  components: 64, referenceDepth: 32, jsonDepth: 64, uriLength: 2048, pathLength: 512,
});
export const RUST_METRICS = Object.freeze({
  successfullyExtractedFiles: "rust/summary/number-of-successfully-extracted-files",
  filesExtractedWithErrors: "rust/summary/number-of-files-extracted-with-errors",
});
const object = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
const byCodeUnit = (a, b) => a < b ? -1 : a > b ? 1 : 0;
const increment = (map, key, amount = 1) => map.set(key, (map.get(key) ?? 0) + amount);
const safeInteger = (value) => Number.isSafeInteger(value) && value >= 0;
const forbidden = /[\u0000-\u001f\u007f-\u009f\u2028-\u202e\u2066-\u2069]/u;
const wellFormed = (value) => typeof value === "string" && value.isWellFormed() && !forbidden.test(value);
const levels = ["error", "warning", "note", "none", "unknown"];
const levelOf = (value, configured, unsupported = false) => {
  if (value !== undefined) return levels.slice(0, 4).includes(value) ? value : "unknown";
  if (unsupported) return "unknown";
  return configured === undefined ? "warning" : levels.slice(0, 4).includes(configured) ? configured : "unknown";
};
export const safeCodeqlVersion = (value) => typeof value === "string" && /^\d{1,4}\.\d{1,4}\.\d{1,4}(?:[+-]\d{1,12})?$/.test(value) ? value : null;
const safeId = (value) => typeof value === "string" && value.length <= 192
  && /^(?:actions|js|rust|cli|lang|codeql-action)\/[A-Za-z0-9][A-Za-z0-9._/-]*$/.test(value)
  && !value.split("/").some((part) => !part || part === "." || part === "..") ? value : null;
const guid = (value) => typeof value === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value)
  ? value.toLowerCase() : null;
const indexOf = (value) => value === undefined || value === -1 ? null : safeInteger(value) ? value : false;
const failure = (reason) => ({ path: null, reason });
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

// Bound nesting before JSON.parse; escaped quotes in messages must not affect the depth counter.
function boundedJson(text) {
  let quoted = false, escaped = false, depth = 0;
  for (const character of text) {
    if (quoted) {
      if (escaped) escaped = false;
      else if (character === "\\") escaped = true;
      else if (character === '"') quoted = false;
    } else if (character === '"') quoted = true;
    else if (character === "{" || character === "[") {
      if (++depth > SARIF_LIMITS.jsonDepth) throw new Error("SARIF_JSON_DEPTH_LIMIT");
    } else if (character === "}" || character === "]") depth -= 1;
  }
  return JSON.parse(text);
}

function readFileEvidence(path, ordinal, remaining) {
  let descriptor, length = 0;
  const result = (fields) => ({ ordinal, consumedBytes: length, ...fields });
  try {
    const before = lstatSync(path);
    if (!before.isFile() || before.isSymbolicLink()) return result({ error: "SARIF_NOT_REGULAR" });
    if (before.size > SARIF_LIMITS.fileBytes || before.size > remaining) return result({ error: "SARIF_BYTE_LIMIT" });
    // A regular file replaced by a FIFO between lstat/open must not block before fstat can reject it.
    descriptor = openSync(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
    const opened = fstatSync(descriptor);
    if (!opened.isFile() || before.dev !== opened.dev || before.ino !== opened.ino || before.size !== opened.size) {
      return result({ error: "SARIF_FILE_CHANGED" });
    }
    // One extra byte detects growth without an unbounded readFile allocation.
    const buffer = Buffer.alloc(Math.min(opened.size + 1, SARIF_LIMITS.fileBytes, remaining));
    while (length < buffer.length) {
      const count = readSync(descriptor, buffer, length, buffer.length - length, null);
      if (count === 0) break;
      length += count;
    }
    const after = fstatSync(descriptor);
    if (length !== opened.size || after.size !== opened.size || after.mtimeMs !== opened.mtimeMs || after.ctimeMs !== opened.ctimeMs) {
      return result({ error: "SARIF_FILE_CHANGED" });
    }
    const bytes = buffer.subarray(0, length);
    const proof = { bytes: length, sha256: sha256(bytes) };
    try {
      return result({ ...proof, log: boundedJson(new TextDecoder("utf-8", { fatal: true }).decode(bytes)) });
    } catch {
      return result({ ...proof, error: "SARIF_JSON_INVALID" });
    }
  } catch {
    return result({ error: "SARIF_READ_FAILED" });
  } finally {
    if (descriptor !== undefined) { try { closeSync(descriptor); } catch { /* no path or OS error is public */ } }
  }
}

/** No filenames, source messages or OS exceptions cross this boundary. */
export function readSarifEvidence(directory) {
  const errors = new Set(), names = [];
  let handle;
  try {
    if (typeof directory !== "string" || !directory) return { files: [], errors: ["SARIF_MISSING"] };
    const stat = lstatSync(directory);
    if (!stat.isDirectory() || stat.isSymbolicLink()) return { files: [], errors: ["SARIF_DIRECTORY_INVALID"] };
    handle = opendirSync(directory);
    for (let count = 0; ; count += 1) {
      const entry = handle.readSync();
      if (!entry) break;
      if (count === SARIF_LIMITS.directoryEntries) { errors.add("SARIF_DIRECTORY_LIMIT"); break; }
      if (entry.name.endsWith(".sarif")) names.push(entry.name);
      if (names.length > SARIF_LIMITS.files) { errors.add("SARIF_FILE_LIMIT"); break; }
    }
  } catch (error) {
    errors.add(error?.code === "ENOENT" ? "SARIF_MISSING" : "SARIF_READ_FAILED");
  } finally {
    if (handle) { try { handle.closeSync(); } catch { errors.add("SARIF_READ_FAILED"); } }
  }
  names.sort(byCodeUnit);
  let bytes = 0;
  const files = names.slice(0, SARIF_LIMITS.files).map((name, ordinal) => {
    const file = readFileEvidence(join(directory, name), ordinal, SARIF_LIMITS.totalBytes - bytes);
    // Invalid/changed files still consumed the shared read budget; proof bytes alone are insufficient.
    bytes += file.consumedBytes;
    if (file.error) errors.add(file.error);
    return file;
  });
  if (!files.length && !errors.size) errors.add("SARIF_MISSING");
  return { files, errors: [...errors] };
}

function sourceRootUrl(sourceRoot) {
  if (!wellFormed(sourceRoot) || !sourceRoot) return null;
  const windows = /^[A-Za-z]:[/\\]/.test(sourceRoot);
  const path = windows ? sourceRoot.replaceAll("\\", "/") : sourceRoot;
  if ((!windows && !path.startsWith("/")) || path.startsWith("//") || path.includes("\\")) return null;
  const parts = path.split("/");
  if (parts.some((part) => part === "." || part === "..")) return null;
  try {
    const encoded = parts.map((part, index) => windows && index === 0 ? part : encodeURIComponent(part)).join("/");
    // Scan the suffix once so long internal slash runs stay linear.
    let end = encoded.length;
    while (end > 0 && encoded[end - 1] === "/") end -= 1;
    const url = new URL(`file://${windows ? "/" : ""}${encoded.slice(0, end)}/`);
    return { url, windows };
  } catch { return null; }
}
export const sourceRootIsValid = (sourceRoot) => sourceRootUrl(sourceRoot) !== null;

function safeUri(raw, base) {
  if (!wellFormed(raw) || !raw || raw.length > SARIF_LIMITS.uriLength
    || raw.includes("\\") || /%2f|%5c/i.test(raw) || raw.startsWith("//")) return null;
  let decoded;
  try { decoded = decodeURIComponent(raw); } catch { return null; }
  if (!wellFormed(decoded) || decoded.includes("\\") || decoded.includes("%")
    || decoded.split("/").some((part) => part === "." || part === "..")) return null;
  const absolute = /^[A-Za-z][A-Za-z0-9+.-]*:/.test(raw);
  if (absolute && !/^file:\/\/\//i.test(raw)) return null;
  if (!absolute && raw.startsWith("/")) return null;
  try {
    const url = new URL(raw, base);
    return url.protocol === "file:" && !url.hostname && !url.search && !url.hash ? url : null;
  } catch { return null; }
}

function underRoot(url, root, directory = false) {
  let path, base;
  try { path = decodeURIComponent(url.pathname); base = decodeURIComponent(root.url.pathname); } catch { return null; }
  const comparable = root.windows ? path.toLowerCase() : path;
  const prefix = root.windows ? base.toLowerCase() : base;
  if (!comparable.startsWith(prefix)) return null;
  let relative = path.slice(base.length);
  if (directory && relative.endsWith("/")) relative = relative.slice(0, -1);
  if ((!relative && !directory) || relative.length > SARIF_LIMITS.pathLength || forbidden.test(relative)
    || relative.includes(":") || relative.split("/").some((part) => part === "." || part === ".." || (!part && relative))) return null;
  return relative;
}

/** Lexical URI binding only: it does not open a reported source path or follow its symlinks. */
function locationResolver(run, sourceRoot, artifacts) {
  const root = sourceRootUrl(sourceRoot), baseMemo = new Map(), artifactMemo = new Map();
  const bases = object(run.originalUriBaseIds) ? run.originalUriBaseIds : {};
  function baseUrl(id, trail = []) {
    if (!root) return null;
    if (id === undefined) return root.url;
    if (!wellFormed(id) || id.length > 128) return null;
    if (baseMemo.has(id)) return baseMemo.get(id);
    if (trail.length >= SARIF_LIMITS.referenceDepth || trail.includes(id)) return null;
    const item = Object.hasOwn(bases, id) ? bases[id] : undefined;
    if (id === "%SRCROOT%" && item === undefined) return root.url;
    if (!object(item)) return null;
    const parent = item.uriBaseId === id ? null : baseUrl(item.uriBaseId, [...trail, id]);
    const url = parent && safeUri(item.uri, parent);
    const relative = url && underRoot(url, root, true);
    const valid = relative !== null && (id !== "%SRCROOT%" || relative === "") ? url : null;
    baseMemo.set(id, valid);
    return valid;
  }
  function direct(location) {
    if (!root) return failure("LOCATION_SOURCE_ROOT_UNKNOWN");
    if (location.uri === undefined) return location.uriBaseId === undefined ? null : failure("LOCATION_INVALID_URI");
    const base = baseUrl(location.uriBaseId);
    if (!base) return failure("LOCATION_UNKNOWN_BASE");
    const url = safeUri(location.uri, base);
    if (!url) return failure("LOCATION_INVALID_URI");
    const path = underRoot(url, root);
    return path === null ? failure("LOCATION_OUTSIDE_SOURCE") : { path, reason: null };
  }
  function resolve(start) {
    if (!object(start)) return failure("LOCATION_MISSING");
    const chain = [], seen = new Set();
    let location = start, ownIndex = null, answer;
    for (;;) {
      const local = direct(location), index = indexOf(location.index);
      if (local?.reason) { answer = local; break; }
      if (index === false || (index !== null && index >= artifacts.length)) { answer = failure("LOCATION_INDEX_INVALID"); break; }
      // artifact[i].location.index == i is the ordinary SARIF self-index, not a cycle.
      if (index === null || index === ownIndex) { answer = local ?? failure("LOCATION_MISSING"); break; }
      chain.push({ index: ownIndex, local });
      if (artifactMemo.has(index)) { answer = artifactMemo.get(index); break; }
      if (seen.has(index)) { answer = failure("LOCATION_REFERENCE_CYCLE"); break; }
      if (chain.length >= SARIF_LIMITS.referenceDepth) { answer = failure("LOCATION_REFERENCE_LIMIT"); break; }
      seen.add(index);
      ownIndex = index;
      location = artifacts[index]?.location;
      if (!object(location)) { answer = failure("LOCATION_MISSING"); break; }
    }
    if (ownIndex !== null) artifactMemo.set(ownIndex, answer);
    for (let position = chain.length - 1; position >= 0; position -= 1) {
      const entry = chain[position];
      if (!answer.reason && entry.local && entry.local.path !== answer.path) answer = failure("LOCATION_CONFLICT");
      if (entry.index !== null) artifactMemo.set(entry.index, answer);
    }
    return answer;
  }
  return resolve;
}

function budget(errors) {
  const used = new Map();
  return (name, values, maximum, optional = true) => {
    if (values === undefined && optional) return [];
    if (!Array.isArray(values)) { errors.add("SARIF_STRUCTURE_INVALID"); return []; }
    const remaining = maximum - (used.get(name) ?? 0);
    if (values.length > remaining) errors.add("SARIF_INPUT_LIMIT");
    const accepted = values.slice(0, Math.max(0, remaining));
    used.set(name, (used.get(name) ?? 0) + accepted.length);
    return accepted;
  };
}

function descriptorResolver(run, take, faults) {
  const driver = object(run.tool?.driver) ? run.tool.driver : {};
  const extensions = take("components", run.tool?.extensions, SARIF_LIMITS.components);
  const components = [driver, ...extensions].map((component) => {
    const tables = {};
    for (const kind of ["rules", "notifications"]) {
      const entries = take("notificationsAndDescriptors", component?.[kind], SARIF_LIMITS.notificationsAndDescriptors);
      const ids = new Map();
      entries.forEach((entry, index) => {
        const id = safeId(entry?.id);
        if (id) ids.set(id, ids.has(id) ? null : index);
      });
      tables[kind] = { entries, ids };
    }
    return tables;
  });
  const invalid = () => { increment(faults, "DESCRIPTOR_UNRESOLVED"); return { id: "unknown", configuredLevel: null }; };
  const resolved = (id, entry, reference) => {
    if (reference.guid !== undefined && (guid(reference.guid) === null || guid(reference.guid) !== guid(entry?.guid))) return invalid();
    return { id, configuredLevel: entry?.defaultConfiguration?.level };
  };
  return (reference, kind, fallbackId, fallbackIndex) => {
    if (reference !== undefined && !object(reference)) return invalid();
    const ref = reference ?? {};
    const primary = ref.id === undefined ? null : safeId(ref.id);
    const fallback = fallbackId === undefined ? null : safeId(fallbackId);
    if ((ref.id !== undefined && !primary) || (fallbackId !== undefined && !fallback)
      || (primary && fallback && primary !== fallback)) return invalid();
    const id = primary ?? fallback;
    const explicit = indexOf(ref.index), legacy = indexOf(fallbackIndex);
    if (explicit === false || legacy === false || (explicit !== null && legacy !== null && explicit !== legacy)) return invalid();
    const index = explicit ?? legacy;
    let component = 0;
    if (ref.toolComponent !== undefined) {
      if (!object(ref.toolComponent)) return invalid();
      const selected = indexOf(ref.toolComponent.index);
      // A guid/name-only reference is not permission to silently use the driver.
      if (selected === null || selected === false || selected >= extensions.length) return invalid();
      const target = extensions[selected];
      if ((ref.toolComponent.guid !== undefined && ref.toolComponent.guid !== target?.guid)
        || (ref.toolComponent.name !== undefined && ref.toolComponent.name !== target?.name)) return invalid();
      component = selected + 1;
    }
    const table = components[component][kind];
    if (index !== null) {
      if (index >= table.entries.length) return invalid();
      const declared = safeId(table.entries[index]?.id);
      if (!declared || table.ids.get(declared) === null) return invalid();
      const suffix = id?.startsWith(`${declared}/`) ? id.slice(declared.length + 1) : null;
      if (id && id !== declared && (!suffix || suffix.includes("/"))) return invalid();
      return resolved(id ?? declared, table.entries[index], ref);
    }
    if (!id || table.ids.get(id) === null) return invalid();
    // SARIF permits one extra hierarchical suffix on a descriptor id, including id-only references.
    const parentId = id.slice(0, id.lastIndexOf("/"));
    const boundIndex = table.ids.has(id) ? table.ids.get(id) : table.ids.get(parentId);
    if (boundIndex === null) return invalid();
    return resolved(id, boundIndex === undefined ? undefined : table.entries[boundIndex], ref);
  };
}

function rustMetrics(rows, resolve, complete) {
  const metrics = Object.fromEntries(Object.keys(RUST_METRICS).map((name) => [name, { value: null, status: "unknown", reason: "missing" }]));
  for (const row of rows) {
    if (!object(row)) continue;
    const id = resolve(row.rule, "rules", row.ruleId).id;
    for (const [name, required] of Object.entries(RUST_METRICS)) {
      const mentioned = [id, row.rule?.id, row.ruleId].includes(required);
      if (!mentioned) continue;
      const previous = metrics[name];
      if (id !== required || !safeInteger(row.value)) {
        metrics[name] = { value: null, status: "unknown", reason: "invalid" };
      } else if (previous.reason === "invalid" || previous.reason === "conflicting") {
        // A later valid row cannot repair earlier conflicting evidence.
      } else if (previous.status === "known" && previous.value !== row.value) {
        metrics[name] = { value: null, status: "unknown", reason: "conflicting" };
      } else metrics[name] = { value: row.value, status: "known", reason: null };
    }
  }
  if (!complete) for (const name of Object.keys(metrics)) metrics[name] = { value: null, status: "unknown", reason: "input-incomplete" };
  return metrics;
}

function limitedCounts(map, maximum = SARIF_LIMITS.groups) {
  const entries = [...map].sort(([a], [b]) => byCodeUnit(a, b));
  return { counts: Object.fromEntries(entries.slice(0, maximum)), omittedGroups: Math.max(0, entries.length - maximum) };
}

/** All totals are computed before public detail sampling. Input truncation is separately unknown. */
export function summarizeSarifEvidence(input, { language, sourceRoot } = {}) {
  const errors = new Set();
  // Accept fixed reader codes only, never an exception string supplied by a caller.
  for (const code of Array.isArray(input?.errors) ? input.errors : []) {
    if (/^SARIF_(?:MISSING|DIRECTORY_INVALID|DIRECTORY_LIMIT|FILE_LIMIT|NOT_REGULAR|BYTE_LIMIT|FILE_CHANGED|JSON_INVALID|READ_FAILED)$/.test(code)) errors.add(code);
    else errors.add("SARIF_READ_FAILED");
  }
  const take = budget(errors), faults = new Map(), ruleCounts = new Map(), alertLevels = new Map();
  const noteLevels = new Map(), groups = new Map(), candidates = new Map(levels.map((level) => [level, []]));
  const files = take("files", input?.files, SARIF_LIMITS.files, false), proofs = [], extraction = [], versions = new Set();
  let runCount = 0, alertCount = 0, resultCount = 0, nonAlertResultCount = 0, unknownCodeqlVersionRuns = 0;
  let notificationCount = 0, executionErrors = 0, unsuccessfulRuns = 0;
  let locationCount = 0, validLocationCount = 0, omittedLocations = 0;
  for (const [fileIndex, file] of files.entries()) {
    proofs.push({ ordinal: fileIndex, bytes: safeInteger(file?.bytes) ? file.bytes : null,
      sha256: typeof file?.sha256 === "string" && /^[0-9a-f]{64}$/.test(file.sha256) ? file.sha256 : null });
    const log = file?.log;
    if (!object(log) || log.version !== "2.1.0" || !Array.isArray(log.runs) || !log.runs.length) { errors.add("SARIF_STRUCTURE_INVALID"); continue; }
    const runs = take("runs", log.runs, SARIF_LIMITS.runs, false);
    for (const [runIndex, run] of runs.entries()) {
      runCount += 1;
      if (!object(run)) { errors.add("SARIF_STRUCTURE_INVALID"); continue; }
      if (run.tool?.driver?.name !== "CodeQL") errors.add("SARIF_TOOL_INVALID");
      const version = safeCodeqlVersion(run.tool?.driver?.semanticVersion ?? run.tool?.driver?.version);
      if (version) versions.add(version);
      else unknownCodeqlVersionRuns += 1;
      const resolveDescriptor = descriptorResolver(run, take, faults);
      const artifacts = take("artifactsAndResults", run.artifacts, SARIF_LIMITS.artifactsAndResults);
      const resolveLocation = locationResolver(run, sourceRoot, artifacts);
      const invocations = take("invocations", run.invocations, SARIF_LIMITS.invocations, false);
      const hasOverrides = invocations.some((invocation) => ["notificationConfigurationOverrides", "ruleConfigurationOverrides"]
        .some((key) => invocation?.[key] !== undefined && (!Array.isArray(invocation[key]) || invocation[key].length > 0)));
      if (hasOverrides) errors.add("SARIF_CONFIGURATION_UNSUPPORTED");
      const results = take("artifactsAndResults", run.results, SARIF_LIMITS.artifactsAndResults, false);
      for (const result of results) {
        if (!object(result)) { errors.add("SARIF_STRUCTURE_INVALID"); continue; }
        resultCount += 1;
        const kind = result.kind === undefined ? "fail" : result.kind;
        if (!["fail", "pass", "notApplicable", "review", "open", "informational"].includes(kind)) {
          errors.add("SARIF_RESULT_KIND_INVALID"); continue;
        }
        if (kind !== "fail") {
          if (result.level !== undefined && result.level !== "none") errors.add("SARIF_RESULT_LEVEL_INVALID");
          else nonAlertResultCount += 1;
          continue;
        }
        alertCount += 1;
        const descriptor = resolveDescriptor(result.rule, "rules", result.ruleId, result.ruleIndex);
        increment(ruleCounts, descriptor.id);
        const level = levelOf(result.level, descriptor.configuredLevel, hasOverrides);
        if (result.level !== undefined && level === "unknown") errors.add("SARIF_RESULT_LEVEL_INVALID");
        increment(alertLevels, level);
      }
      if (!invocations.length) errors.add("SARIF_STRUCTURE_INVALID");
      let unsuccessful = false;
      for (const invocation of invocations) {
        if (typeof invocation?.executionSuccessful !== "boolean") errors.add("SARIF_STRUCTURE_INVALID");
        if (invocation?.executionSuccessful === false) unsuccessful = true;
        for (const [kind, field] of [["execution", "toolExecutionNotifications"], ["configuration", "toolConfigurationNotifications"]]) {
          const notifications = take("notificationsAndDescriptors", invocation?.[field], SARIF_LIMITS.notificationsAndDescriptors);
          for (const note of notifications) {
            if (!object(note)) { errors.add("SARIF_STRUCTURE_INVALID"); continue; }
            notificationCount += 1;
            const resolvedDescriptor = resolveDescriptor(note.descriptor, "notifications");
            const level = levelOf(note.level, resolvedDescriptor.configuredLevel, hasOverrides);
            if (note.level !== undefined && level === "unknown") errors.add("SARIF_NOTIFICATION_LEVEL_INVALID");
            increment(noteLevels, level);
            if (kind === "execution" && level === "error") executionErrors += 1;
            const descriptor = resolvedDescriptor.id;
            const associatedRule = note.associatedRule === undefined ? null : resolveDescriptor(note.associatedRule, "rules").id;
            const key = JSON.stringify([kind, descriptor, associatedRule, level]);
            increment(groups, key);
            if (note.locations !== undefined && !Array.isArray(note.locations)) { increment(faults, "LOCATION_INVALID"); continue; }
            for (const location of note.locations ?? []) {
              locationCount += 1;
              // Total locations also need a bound when a single notification contains a huge array.
              if (locationCount > SARIF_LIMITS.notificationsAndDescriptors) { errors.add("SARIF_INPUT_LIMIT"); break; }
              const resolved = resolveLocation(location?.physicalLocation?.artifactLocation);
              if (!resolved.path) { omittedLocations += 1; increment(faults, resolved.reason); continue; }
              validLocationCount += 1;
              const details = candidates.get(level);
              if (details.length >= SARIF_LIMITS.locations) continue;
              const region = location?.physicalLocation?.region;
              details.push({ file: fileIndex, run: runIndex, kind, descriptor, associatedRule, level, path: resolved.path,
                line: Number.isSafeInteger(region?.startLine) && region.startLine > 0 ? region.startLine : null,
                column: Number.isSafeInteger(region?.startColumn) && region.startColumn > 0 ? region.startColumn : null });
            }
          }
        }
      }
      if (unsuccessful) unsuccessfulRuns += 1;
      const rawMetrics = run.properties?.metricResults;
      const rows = take("metrics", rawMetrics, SARIF_LIMITS.metrics);
      extraction.push({ file: fileIndex, run: runIndex,
        metrics: language === "rust" ? rustMetrics(rows, resolveDescriptor, rows.length === (rawMetrics?.length ?? 0)) : null });
    }
  }
  if (!files.length) errors.add("SARIF_MISSING");
  const complete = errors.size === 0;
  if (!complete) for (const run of extraction) if (run.metrics) {
    for (const name of Object.keys(run.metrics)) run.metrics[name] = { value: null, status: "unknown", reason: "input-incomplete" };
  }
  // A known zero is valid evidence, but it does not establish a successful extraction.
  const knownRust = language === "rust" && extraction.length > 0
    && extraction.every((run) => Object.values(run.metrics).every((metric) => metric.status === "known")
      && run.metrics.successfullyExtractedFiles.value > 0);
  const metricErrors = extraction.some((run) => (run.metrics?.filesExtractedWithErrors.value ?? 0) > 0);
  const descriptorReferencesComplete = !faults.get("DESCRIPTOR_UNRESOLVED");
  const coverage = !complete ? "unknown" : noteLevels.get("error") || unsuccessfulRuns || metricErrors ? "partial"
    : knownRust && descriptorReferencesComplete && !noteLevels.get("unknown") && !alertLevels.get("unknown") ? "complete" : "unknown";
  const selectedLocations = levels.flatMap((level) => candidates.get(level)).slice(0, SARIF_LIMITS.locations);
  const grouped = [...groups].sort(([a], [b]) => byCodeUnit(a, b)).slice(0, SARIF_LIMITS.groups).map(([key, count]) => {
    const [kind, descriptor, associatedRule, level] = JSON.parse(key);
    return { kind, descriptor, associatedRule, level, count };
  });
  const rules = limitedCounts(ruleCounts);
  return {
    evidenceSchemaVersion: 1, valid: complete, errors: [...errors].sort(byCodeUnit), countsComplete: complete, descriptorReferencesComplete,
    files: proofs, sarifFiles: files.length, runCount, codeqlVersions: [...versions].sort(byCodeUnit),
    unknownCodeqlVersionRuns, codeqlVersion: complete && versions.size === 1 && unknownCodeqlVersionRuns === 0 ? [...versions][0] : null,
    alertCount: complete ? alertCount : null, observedAlertCount: alertCount,
    resultCount: complete ? resultCount : null, observedResultCount: resultCount, nonAlertResultCount, rules: rules.counts,
    omittedRuleGroups: rules.omittedGroups, levels: Object.fromEntries(alertLevels), coverage,
    unsuccessfulRuns, extractionErrors: executionErrors,
    diagnostics: { count: complete ? notificationCount : null, observedCount: notificationCount,
      levels: Object.fromEntries(noteLevels), groups: grouped, omittedGroups: Math.max(0, groups.size - grouped.length),
      locationCount: complete ? locationCount : null, observedLocationCount: locationCount,
      locations: selectedLocations, omittedLocations,
      sampledOutLocations: Math.max(0, validLocationCount - selectedLocations.length), faults: Object.fromEntries(faults) },
    extraction: { basis: language === "rust" ? "reported-rust-file-metrics" : "unsupported-language-metrics", runs: extraction },
  };
}

/** Bound the whole public record; counts survive detail removal. Never serialize the input log. */
export function boundEvidenceRecord(record) {
  record.outputDetailsTruncated = false;
  let bytes = Buffer.byteLength(JSON.stringify(record));
  let omitted = 0;
  while (bytes > SARIF_LIMITS.recordBytes - 128 && record.diagnostics?.locations.length) {
    record.diagnostics.locations.pop();
    record.diagnostics.sampledOutLocations += 1;
    omitted += 1;
    bytes = Buffer.byteLength(JSON.stringify(record));
  }
  while (bytes > SARIF_LIMITS.recordBytes - 128 && record.diagnostics?.groups.length) {
    record.diagnostics.groups.pop();
    record.diagnostics.omittedGroups += 1;
    omitted += 1;
    bytes = Buffer.byteLength(JSON.stringify(record));
  }
  record.outputDetailsTruncated = omitted > 0 || (record.diagnostics?.sampledOutLocations ?? 0) > 0
    || (record.diagnostics?.omittedGroups ?? 0) > 0 || (record.omittedRuleGroups ?? 0) > 0;
  return record;
}
