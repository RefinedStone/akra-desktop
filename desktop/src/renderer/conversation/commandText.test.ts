import { describe, expect, it } from "vitest";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { toPendingApproval } from "./approvals";
import { withoutSetup } from "./commandText";
import { stepDetail, type StepItem, stepSummary } from "./turnBlocks";

const SHELL = `'C:\\Program Files\\WindowsApps\\Example.Runtime.v26-1218-836-0_26.1218.836.0_x64__abcdefghijklm\\dependencies\\native\\powershell\\pwsh.exe' -Command `;
const command = (script: string, commandActions: unknown = [{ type: "unknown", command: script }]) =>
  ({ type: "commandExecution", id: "c", command: `${SHELL}'${script}'`, status: "completed", commandActions, aggregatedOutput: "done" }) as unknown as StepItem;

describe("command text", () => {
  it("shows the command and not the path of the shell", () => {
    expect(stepSummary(command("git status --short"))).toBe("git status --short");
    expect(stepDetail(command("git status --short"))).toEqual({ command: "git status --short", output: "done", error: null, fullCommand: `${SHELL}'git status --short'` });
  });

  it("keeps the whole command when the actions can be only a part of it", () => {
    const actions = [{ type: "read", command: "cat a", name: "a", path: "a" }, { type: "unknown", command: "wc" }];
    expect(stepDetail(command("cat a | wc", actions)).command).toContain(SHELL);
    expect(stepDetail(command("cat a", actions.slice(0, 1))).command).toContain(SHELL);
    expect(stepDetail(command("cat a | wc", actions))).not.toHaveProperty("fullCommand");
  });

  it("starts the summary after the setup of the shell", () => {
    expect(withoutSetup("[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $env:CI = 'a;b'\nSet-Location 'C:\\a & b'; rg x")).toBe("rg x");
    expect(withoutSetup("cd app && npm test && cd ..")).toBe("npm test && cd ..");
    expect(withoutSetup("Set-Location app")).toBe("Set-Location app");
    expect(withoutSetup("cd app;")).toBe("cd app;");
    expect(withoutSetup("cdk deploy; ls")).toBe("cdk deploy; ls");
  });

  it("names a changed file with its folder", () => {
    const changes = [{ path: "C:\\work\\shop\\src\\cart\\index.ts" }, { path: "/work/shop/README.md" }, { path: "a.ts" }];
    expect(stepSummary({ type: "fileChange", id: "f", status: "completed", changes } as unknown as ThreadItem as StepItem)).toBe("cart/index.ts, shop/README.md, a.ts");
  });

  it("keeps the whole command of an approval beside the short one", () => {
    const params = { threadId: "t", turnId: "u", itemId: "i", command: `${SHELL}'git push'` };
    const method = "item/commandExecution/requestApproval";
    expect(toPendingApproval(method, { ...params, commandActions: [{ type: "unknown", command: "git push" }] }, 1)).toMatchObject({ command: "git push", fullCommand: params.command });
    expect(toPendingApproval(method, params, 1)).toMatchObject({ command: params.command });
    expect(toPendingApproval(method, { ...params, commandActions: null }, 1)).not.toHaveProperty("fullCommand");
  });
});
