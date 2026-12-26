// 앱의 "새 기능" 창에 보일 목록이다. 빌드할 때 커밋 제목에서 모으므로 따로 쓰는 문서가 없다.
import { execFileSync } from "node:child_process";

const FEATURE = /^feat\(desktop\)!?: /;

/** 최근 30일의 Desktop 기능이다. 새것이 앞이다. git 이나 기록이 없는 곳에서 빌드하면 빈 목록이다. */
export function newFeatures(cwd) {
  try {
    const log = execFileSync("git", ["log", "--since=30 days ago", "--format=%H%x09%cI%x09%s"],
      { cwd, encoding: "utf8", windowsHide: true, maxBuffer: 1 << 24, stdio: ["ignore", "pipe", "ignore"] });
    return log.split("\n").flatMap((line) => {
      const [id, at, title = ""] = line.split("\t");
      return FEATURE.test(title) ? [{ id, at: new Date(at).toISOString(), title: title.replace(FEATURE, "").replace(/ \(#\d+\)$/, "") }] : [];
    }).slice(0, 200);
  } catch {
    return [];
  }
}
