import { expect, it } from "vitest";

import { changedFolders, otherRepositories } from "./reviewRepositories";
import type { TurnView } from "./transcript";

const turn = (status: string, ...paths: string[]) => ({ items: [{ type: "fileChange", id: "f", status, changes: paths.map((path) => ({ path, kind: { type: "update", move_path: null }, diff: "" })) }] }) as unknown as TurnView;

it("asks once for each folder, the latest change first, and only for applied changes", () => {
  expect(changedFolders([turn("completed", "/app/src/a.ts", "/app/src/b.ts"), turn("failed", "/no/c.ts"), turn("completed", "docs/d.md", "/fix/e.ts")], "/app/"))
    .toEqual(["/app/docs/d.md", "/fix/e.ts", "/app/src/a.ts"]);
});

it("names each other repository once and leaves out the one of the work folder", async () => {
  const git = { gitRoots: async (paths: readonly string[]) => paths.map((path) => path.startsWith("/app") ? "/app" : path.startsWith("/fix") ? "/fix" : null) };
  // 작업 폴더가 저장소의 하위 폴더이면, 그 저장소의 다른 파일은 이미 보인다.
  expect(await otherRepositories(git, "/app/desktop", ["/app/docs/a.md", "/fix/a.ts", "/tmp/b.ts", "/fix/c/d.ts"])).toEqual(["/fix"]);
  expect(await otherRepositories(git, "/notes", ["/app/a.md"])).toEqual(["/app"]);
});
