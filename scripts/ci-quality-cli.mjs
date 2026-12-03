// Shared command-line parts of the quality tool wrappers (scripts/ci-quality-*.mjs).
// Each wrapper keeps its own tool logic; only the identical skeleton lives here.
import { appendFileSync, mkdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { PassThrough } from "node:stream";
import { fileURLToPath, pathToFileURL } from "node:url";
import { validatePolicy } from "./ci-quality-bench.mjs";

const DEFAULT_POLICY = join(dirname(fileURLToPath(import.meta.url)), "ci-quality-policy.json");

/** Loads and validates the trusted policy (AKRA_CI_QUALITY_POLICY overrides the checked-in file). */
export const loadPolicy = (path = process.env.AKRA_CI_QUALITY_POLICY || DEFAULT_POLICY) =>
  validatePolicy(JSON.parse(readFileSync(path, "utf8")));

/** Returns the policy entry of one tool, or throws when the policy has none. */
export function findTool(policy, id) {
  const tool = policy.tools.find((entry) => entry.id === id);
  if (!tool) throw new Error(`the policy has no ${id} entry`);
  return tool;
}

/** A stream that keeps everything written to it, for reading tool output after the run. */
export function collector() {
  const stream = new PassThrough();
  const chunks = [];
  stream.on("data", (chunk) => chunks.push(chunk));
  return { stream, text: () => Buffer.concat(chunks).toString() };
}

/** Appends one run record to <results>/runs.jsonl (AKRA_CI_QUALITY_RESULTS, default artifacts/ci-quality). */
export function appendRunRecord(record, environment = process.env) {
  const results = environment.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
  mkdirSync(results, { recursive: true });
  appendFileSync(join(results, "runs.jsonl"), JSON.stringify(record) + "\n");
}

/** Adds text to the job summary when the runner provides one. */
export function writeStepSummary(text, environment = process.env) {
  if (environment.GITHUB_STEP_SUMMARY) appendFileSync(environment.GITHUB_STEP_SUMMARY, text + "\n");
}

/** Advisory findings never fail the step; a tool failure does; enforced mode fails on blocking findings. */
export const stepExitCode = (tool, record, blocking = record.findings === "present") =>
  record.execution === "completed" ? (tool.mode === "enforced" && blocking ? 1 : 0) : 1;

/** True when the module was started directly with node, not imported by a test. */
export const isMain = (moduleUrl) => Boolean(process.argv[1]) && moduleUrl === pathToFileURL(process.argv[1]).href;

/** Value after a `--name` flag in an argument list, or undefined. */
export const option = (args, name) => {
  const index = args.indexOf(name);
  return index === -1 ? undefined : args[index + 1];
};

/** Returns a required command-line argument, or throws the usage text. */
export function requireArgument(value, usage) {
  if (!value) throw new Error(usage);
  return value;
}

/** Prints the result of an install command: the binary when installed, or that the tool is disabled. */
export const reportInstall = (installed, binary, id) =>
  console.log(installed ? `installed ${binary}` : `${id} is disabled; nothing installed`);

/** Absolute path of a binary in the bin directory given to the self-test command. */
export const selfTestBinary = (directory, name) =>
  join(resolve(requireArgument(directory, "usage: self-test <bin-directory>")), name);
