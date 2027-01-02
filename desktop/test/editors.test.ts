import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { describe, expect, it, vi } from "vitest";

import { chosenEditor, findByAddress, findJetBrains, openWith, programFolders } from "../src/main/editors";

async function inFolder(run: (folder: string) => Promise<void>): Promise<void> {
  const folder = await mkdtemp(join(tmpdir(), "akra-editors-"));
  try {
    await run(folder);
  } finally {
    await rm(folder, { recursive: true, force: true, maxRetries: 5 });
  }
}

describe("editors", () => {
  it("lists only the editors that registered their address, VS Code first", () => {
    expect(findByAddress((address) => ["zed://", "antigravity://", "vscode://"].includes(address)).map(({ id }) => id)).toEqual(["vscode", "antigravity", "zed"]);
    expect(findByAddress(() => false)).toEqual([]);
  });

  it("finds the newest JetBrains product, but the first one on PATH wins", () => inFolder(async (root) => {
    for (const name of ["PyCharm 2023.1.6", "PyCharm 2024.10", "PyCharm 2024.3", "WebStorm 2025.1", "WebStorm 2026.1"]) {
      await mkdir(join(root, "JetBrains", name, "bin"), { recursive: true });
      await writeFile(join(root, "JetBrains", name, "bin", name.startsWith("PyCharm") ? "pycharm64.exe" : "webstorm64.exe"), "");
    }
    // 폴더는 편집기가 아니다. 상대 경로의 PATH 는 보지 않는다.
    await mkdir(join(root, "JetBrains", "Rider 2026.1", "bin", "rider64.exe"), { recursive: true });
    const bin = (name: string) => join(root, "JetBrains", name, "bin");
    const folders = await programFolders("win32", { ProgramFiles: root, PATH: ["bin", bin("WebStorm 2025.1"), bin("WebStorm 2026.1")].join(delimiter) });
    expect(folders).not.toContain("bin");
    expect(await findJetBrains(folders, "win32")).toEqual([
      { id: "webstorm", name: "WebStorm", executable: join(bin("WebStorm 2025.1"), "webstorm64.exe") },
      { id: "pycharm", name: "PyCharm", executable: join(bin("PyCharm 2024.10"), "pycharm64.exe") },
    ]);
  }));

  it("looks at PATH on every system", async () => {
    const PATH = [resolve("/tools/one"), resolve("/tools/two")].join(delimiter);
    for (const platform of ["darwin", "linux", "win32"] as const) expect((await programFolders(platform, { PATH })).slice(0, 2)).toEqual(PATH.split(delimiter));
  });

  it("uses the first editor when the chosen one is gone, and none for the file manager", () => {
    const found = [{ id: "vscode", name: "VS Code" }, { id: "zed", name: "Zed" }];
    expect(["auto", "zed", "removed", "folder"].map((choice) => chosenEditor(found, choice)?.id)).toEqual(["vscode", "zed", "vscode", undefined]);
    expect(chosenEditor([], "auto")).toBeNull();
  });

  it("opens an address with the line, and rejects when a program does not start", () => inFolder(async (folder) => {
    const openAddress = vi.fn(async () => undefined);
    await openWith({ id: "cursor", name: "Cursor" }, "C:\\work\\a b.ts", 7, openAddress);
    expect(openAddress.mock.calls).toEqual([["cursor://file/C:/work/a%20b.ts:7"]]);
    await expect(openWith({ id: "idea", name: "IntelliJ IDEA", executable: join(folder, "none.exe") }, "a.ts", 1, openAddress)).rejects.toThrow();
    expect(openAddress).toHaveBeenCalledTimes(1);
  }));

  it.runIf(process.platform !== "win32")("gives a program the line and the whole path as one argument", () => inFolder(async (folder) => {
    const executable = join(folder, "idea");
    await writeFile(executable, "#!/bin/sh\nprintf '%s\\n' \"$@\" > args.new && mv args.new args\n", { mode: 0o755 });
    await openWith({ id: "idea", name: "IntelliJ IDEA", executable }, "/work/a b;c.ts", 12, async () => undefined);
    await vi.waitFor(async () => expect(await readFile(join(folder, "args"), "utf8")).toBe("--line\n12\n/work/a b;c.ts\n"));
  }));
});
