// 변경 패널에서 바뀐 줄의 글자를 찾을 때, 바뀐 글을 한 번에 읽는다. 찾기는 renderer 가 한다: 글자를 하나 더 써도 git 을 다시 부르지 않는다.
import { resolve } from "node:path";

import type { GitChangedText } from "../shared/bridge";
import { readUntrackedFile } from "./gitFileContent";
import { failureMessage, requireDirectory, runGit } from "./gitStatus";

const CHANGED_TEXT_LIMIT = 4 << 20;
/** 변경 목록이 새 폴더를 파일로 나누는 한도와 같다. 그보다 많은 폴더는 목록에도 파일로 나오지 않는다. */
const NEW_FILE_LIMIT = 200;
const NEW_FILE_BATCH = 16;

export async function readGitChangedText(cwdInput: unknown, source: unknown): Promise<GitChangedText> {
  if (source !== "head_worktree" && source !== "head_index" && source !== "index_worktree") throw new Error("지원하지 않는 비교 기준입니다.");
  const cwd = await requireDirectory(cwdInput);
  const top = await runGit(cwd, ["rev-parse", "--show-toplevel"], 4096);
  if (top.code !== 0) throw new Error(failureMessage(top, "git 저장소가 아닙니다."));
  const root = resolve(top.stdout.trim());
  // 첫 커밋 전에는 HEAD 가 없다. 그때 `--cached` 는 스테이지를 빈 트리와 비교한다.
  const born = source === "head_worktree" && (await runGit(root, ["rev-parse", "--verify", "-q", "HEAD"], 256)).code === 0;
  const base = source === "index_worktree" ? [] : born ? ["HEAD"] : ["--cached"];
  const [diff, others] = await Promise.all([
    runGit(root, ["diff", ...base, "--unified=0", "--no-color", "--no-ext-diff", "--no-textconv", "--find-renames", "--src-prefix=a/", "--dst-prefix=b/", "--no-relative"], CHANGED_TEXT_LIMIT),
    source === "head_index" ? null : runGit(root, ["ls-files", "-o", "--exclude-standard", "-z"], CHANGED_TEXT_LIMIT),
  ]);
  if (diff.code !== 0) throw new Error(failureMessage(diff, "git diff 가 실패했습니다."));
  const paths = (others?.stdout ?? "").split("\0").filter((path) => path && !path.endsWith("/"));
  const created: { path: string; text: string }[] = [];
  let size = 0, truncated = diff.truncated || others?.truncated === true || paths.length > NEW_FILE_LIMIT;
  for (let start = 0; start < Math.min(paths.length, NEW_FILE_LIMIT) && size < CHANGED_TEXT_LIMIT; start += NEW_FILE_BATCH) {
    const batch = paths.slice(start, Math.min(start + NEW_FILE_BATCH, NEW_FILE_LIMIT));
    const contents = await Promise.all(batch.map((path) => readUntrackedFile(root, resolve(root, path)).catch(() => null)));
    contents.forEach((content, index) => {
      if (content?.kind !== "content") return;
      size += content.text.length;
      truncated ||= content.truncated;
      created.push({ path: batch[index]!, text: content.text });
    });
  }
  return { patch: diff.stdout, created, truncated: truncated || size >= CHANGED_TEXT_LIMIT };
}
