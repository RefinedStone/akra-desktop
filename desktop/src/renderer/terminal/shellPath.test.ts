import { describe, expect, it } from "vitest";
import { onlyMineCommand, shellPath } from "./shellPath";

describe("a dropped path in the terminal", () => {
  it("is one argument that the shell does not expand", () => {
    expect(shellPath("C:\\dev\\앱\\a.ts", true)).toBe("C:\\dev\\앱\\a.ts");
    expect(shellPath("C:\\My $files\\it's.ts", true)).toBe("'C:\\My $files\\it''s.ts'");
    expect(shellPath("C:\\work\\a\u2019;Write-Output injected;#", true)).toBe("'C:\\work\\a\u2019\u2019;Write-Output injected;#'");
    expect(shellPath("/w/a b;rm.ts", false)).toBe("'/w/a b;rm.ts'");
    expect(shellPath("/w/it's\\x", false)).toBe("'/w/it'\\''s\\x'");
  });

  it("refuses a name that could run a command, and a file that is not on the disk", () => {
    expect(shellPath("/w/a\nrm -rf x", false)).toBeNull();
    expect(shellPath("", false)).toBeNull();
  });

  it("is quoted in the command that keeps a file to its owner", () => {
    expect(onlyMineCommand("C:\\My files\\a.toml", true)).toBe("icacls 'C:\\My files\\a.toml' /inheritance:r /grant:r \"${env:USERNAME}:F\"");
    expect(onlyMineCommand("/home/a b/a.toml", false)).toBe("chmod 600 '/home/a b/a.toml'");
    expect(onlyMineCommand("/home/a\nb", false)).toBeNull();
  });
});
