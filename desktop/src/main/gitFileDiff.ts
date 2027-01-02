import { createHash } from "node:crypto";
import type { GitFileDiff, GitDiffSnapshot } from "../shared/bridge";
import { isConflictStatus } from "../shared/gitChange";
import { t } from "../shared/i18n";
import { readUntrackedFile, FILE_DIFF_LIMIT } from "./gitFileContent";
import { repositoryFile, runGit, failureMessage, currentChange, anyContentFilter, snapshotGitFilePlan, localWorktreeRead, FILTER_MESSAGE, CHANGED_SINCE_CONFIRMATION, type GitReadOptions, type RepositoryFile } from "./gitStatus";
import { captureBlob, captureWorkingFile, capturedText } from "./gitSnapshotContent";
import { retainDiffSnapshot } from "./gitDiffContext";
const DIFF_PATH_OPTIONS = ["--src-prefix=a/", "--dst-prefix=b/", "--no-relative"];

/** 파일 하나의 변경이다. 추적 중인 파일은 HEAD 대비 git diff, 새 파일은 내용이다. */
export async function readGitFileDiff(cwdInput: unknown, path: unknown, untracked: unknown, source?: unknown, localOnly = false): Promise<GitFileDiff> {
  const file = await repositoryFile(cwdInput, path);
  const options = localOnly ? await localWorktreeRead(file.root) : undefined;
  if (source !== undefined) return readSourceDiff(file, source, options);
  const { cwd, root, target, pathspec } = file;
  if (untracked === true) {
    return readUntrackedFile(root, target);
  }
  // An unborn repository has no HEAD. Git's cached diff compares the index with the empty tree.
  const head = await runGit(cwd, ["rev-parse", "--verify", "-q", "HEAD"], 4096, options);
  const base = head.code === 0 ? ["HEAD"] : ["--cached"];
  const output = await runGit(cwd, ["diff", ...base, "--no-color", "--no-ext-diff", "--no-textconv", ...DIFF_PATH_OPTIONS,
    ...(localOnly ? ["--ignore-submodules=dirty"] : []), "--", pathspec], FILE_DIFF_LIMIT, options);
  if (output.code !== 0) {
    throw new Error(failureMessage(output, t("main.gitDiffFailed")));
  }
  return { kind: "gitDiff", text: output.stdout, truncated: output.truncated };
}

/** Explicitly distinguish HEAD, index and working-copy comparisons. Never reconstruct full files from a patch. */
async function readSourceDiff(file: RepositoryFile, sourceInput: unknown, options?: GitReadOptions): Promise<GitFileDiff> {
  if (sourceInput !== "head_worktree" && sourceInput !== "head_index" && sourceInput !== "index_worktree" &&
      sourceInput !== "untracked" && sourceInput !== "worktree_file" && sourceInput !== "review_untracked_origin") {
    throw new Error(t("main.baseUnsupported"));
  }
  const change = await currentChange(file, options);
  if (change?.directory || (change && isConflictStatus(change.status)) ||
      (sourceInput !== "review_untracked_origin" && sourceInput !== "worktree_file" &&
        change && change.untracked !== (sourceInput === "untracked"))) {
    throw new Error(t("main.baseUnusable"));
  }
  const original = change?.originalPath ? await repositoryFile(file.root, change.originalPath) : null;
  if (await anyContentFilter(file.root, [file.relativePath, ...(original ? [original.relativePath] : [])])) {
    throw new Error(FILTER_MESSAGE);
  }
  const before = await snapshotGitFilePlan(file, original);
  const missing = !change && !before.indexEntries && before.targetState === null;
  // Resolve the review from the same Git state that guards capture. A receipt's
  // original comparison stays strict when attachment preflight reads it.
  const source = sourceInput === "review_untracked_origin"
    ? before.indexEntries && before.targetState !== null ? "worktree_file"
      : change && !change.untracked ? "head_worktree" : "untracked"
    : sourceInput;
  // A staged rename already has its new path in the index. Only the worktree status
  // column identifies a rename between the index and the working copy.
  const comparisonOriginal = source === "index_worktree" && !/[RC]/.test(change?.status[1] ?? "") ? null : original;
  if (!change && !missing && (source === "untracked" || !before.indexEntries)) {
    throw new Error(t("main.baseUnusable"));
  }
  if (source === "worktree_file" && !before.indexEntries && !change?.untracked) {
    throw new Error(t("main.chooseTracked"));
  }
  const capture = async () => {
    const stagedDeletion = change?.status[0] === "D" && !before.indexEntries;
    const [old, next] = await Promise.all([
      source === "untracked" || source === "worktree_file" ? capturedText("")
        : captureBlob(comparisonOriginal ?? file, source === "index_worktree" ? "index" : before.headOid, options),
      source === "head_index" ? captureBlob(file, "index", options)
        : stagedDeletion && (source === "head_worktree" || source === "index_worktree") ? capturedText("")
        : captureWorkingFile(file),
    ]);
    return { old, new: next };
  };
  const emptyBase = source === "head_worktree" && before.headOid === null
    ? await runGit(file.root, ["hash-object", "-t", "tree", "--stdin"], 256, options) : null;
  if (emptyBase && (emptyBase.code !== 0 || emptyBase.truncated || emptyBase.timedOut)) {
    throw new Error(failureMessage(emptyBase, "Cannot resolve empty tree."));
  }
  const read = async (): Promise<GitFileDiff> => {
    if (source === "untracked" && missing) return { kind: "gitDiff", text: "", truncated: false };
    if (source === "untracked" || source === "worktree_file") return readUntrackedFile(file.root, file.target);
    const args = source === "head_index" ? ["--cached", ...(before.headOid ? [before.headOid] : [])]
      : source === "head_worktree" ? [before.headOid ?? emptyBase?.stdout.trim() ?? ""] : [];
    const result = await runGit(file.root, ["diff", ...args, "--no-color", "--no-ext-diff", "--no-textconv", "--find-renames", ...DIFF_PATH_OPTIONS,
      ...(options ? ["--ignore-submodules=dirty"] : []), "--", file.pathspec, ...(comparisonOriginal ? [comparisonOriginal.pathspec] : [])], FILE_DIFF_LIMIT, options);
    if (result.code !== 0 || result.timedOut) throw new Error(failureMessage(result, t("main.gitDiffFailed")));
    return { kind: "gitDiff", text: result.stdout, truncated: result.truncated };
  };
  // Each pair reads independent Git state. The second pair starts after the first ends, so a change
  // during either pair still makes a pair differ. Parallel reads only remove process start-up waits (#2949).
  const [contents, result] = await Promise.all([capture(), read()]);
  const [repeatedContents, repeat] = await Promise.all([capture(), read()]);
  const [after, updated, common] = await Promise.all([snapshotGitFilePlan(file, original), currentChange(file, options),
    runGit(file.root, ["rev-parse", "--path-format=absolute", "--git-common-dir"], 4096, options)]);
  if (JSON.stringify(before) !== JSON.stringify(after) || JSON.stringify(result) !== JSON.stringify(repeat) ||
      JSON.stringify(contents) !== JSON.stringify(repeatedContents) ||
      updated?.status !== change?.status || updated?.originalPath !== change?.originalPath) {
    throw new Error(CHANGED_SINCE_CONFIRMATION);
  }
  const snapshotId = createHash("sha256").update(JSON.stringify([file.root, file.relativePath, change?.originalPath ?? null, source, before, result, contents.old.info, contents.new.info])).digest("hex");
  if (common.code !== 0 || common.truncated || common.timedOut) throw new Error(t("main.originUnknown"));
  const binary = result.kind === "binary" || (result.kind === "gitDiff" && /^(Binary files .* differ|GIT binary patch)\r?$/m.test(result.text));
  const snapshot: GitDiffSnapshot = { source, snapshotId, headOid: before.headOid, path: file.relativePath,
    worktreeId: file.root, repositoryId: common.stdout.trim(),
    originalPath: comparisonOriginal?.relativePath ?? null,
    contentStatus: binary ? "binary" : result.truncated ? "truncated" : result.kind === "content" ? "complete" : "patch_only",
    contents: { capturedAt: new Date().toISOString(), root: file.root,
      indexFingerprint: createHash("sha256").update(before.indexEntries).digest("hex"),
      old: contents.old.info, new: contents.new.info } };
  retainDiffSnapshot({ snapshot, file, original, guard: before, ...contents });
  return { ...result, snapshot };
}
