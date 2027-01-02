import { describe, expect, it } from "vitest";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { toPendingApproval } from "./approvals";
import { commandTitle, foundNothing, withoutSetup } from "./commandText";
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

describe("commandTitle", () => {
  const title = (script: string, cwd = "C:\\work\\app") => commandTitle(script, cwd);

  it("names the program that runs a script, and the first thing that the script does", () => {
    expect(title("@'\r\nimport json, os; from pathlib import Path\r\nroot = Path(r'C:\\work\\data')\r\ndef load(p):\r\n    return json.loads(p.read_text())\r\n\r\nrows = load(root / 'a.json')\r\nprint(len(rows))\r\n'@ | python -X utf8 -"))
      .toBe("python · rows = load(root / 'a.json')");
    expect(title("cd /srv/app && python3 - <<'EOF'\nimport sys\nprint(sys.argv)\nEOF", "/srv/app")).toBe("python3 · print(sys.argv)");
    expect(title("@'\nimport json\n'@ | python -")).toBe("python · import json");
    expect(title("wc -c <<< 'a'\nls")).toBe("wc -c <<< 'a'");
  });

  it("names the file that a text goes to, and not the text", () => {
    expect(title("@'\n# 비밀 계획\n'@ | Set-Content -Encoding utf8 -LiteralPath 'C:\\work\\app\\docs\\plan.md'")).toBe("Set-Content -Encoding utf8 -LiteralPath 'docs\\plan.md'");
    expect(title("cat > notes.md <<EOF\nhello\nEOF", "/srv/app")).toBe("cat > notes.md");
    expect(title("cat <<'EOF' > /srv/app/notes.md\nhello\nEOF", "/srv/app")).toBe("cat > notes.md");
    expect(title("cat <<EOF | kubectl apply -f -\nhello\nEOF", "/srv/app")).toBe("cat | kubectl apply -f -");
    expect(title("python3 - <<'EOF' > out.txt\nprint(1)\nEOF", "/srv/app")).toBe("python3 · print(1)");
  });

  it("skips names, functions, and settings that come before the work", () => {
    expect(title("$ErrorActionPreference='Stop'; $w='C:\\work\\long name'\nfunction Invoke-X { param($a) if ($a) { adb $a } }\nInvoke-X devices")).toBe("Invoke-X devices");
    expect(title("$w='C:\\work'")).toBe("$w='C:\\work'");
    expect(title("$n = Get-Date; $n")).toBe("$n = Get-Date; $n");
  });

  it("skips a shell name for plain text, but not one that holds work", () => {
    expect(commandTitle("S=/tmp/out; cd /w && N=3\nnpm test", "")).toBe("npm test");
    for (const script of ["A=$(git log); echo $A", "$r=Invoke-Check; $r", "A=1 npm test", "A=1"]) expect(commandTitle(script, "")).toBe(script);
  });

  it("shortens long absolute paths, and leaves addresses and short paths", () => {
    expect(title("Get-Content C:\\Work\\App\\src\\a.ts -Tail 5")).toBe("Get-Content src\\a.ts -Tail 5");
    expect(title("Get-Content 'C:\\Users\\a b\\x\\y\\log.txt'; rg z D:\\q")).toBe("Get-Content '…/y/log.txt'; rg z D:\\q");
    expect(title("curl https://example.com/a/b/c/d")).toBe("curl https://example.com/a/b/c/d");
    expect(title("cat /srv/app/src/a.ts '/srv/app/b c' --out=/srv/app/d /srv/application/b", "/srv/app/")).toBe("cat src/a.ts 'b c' --out=d /srv/application/b");
    for (const other of ["curl https://host/srv/app/path", "cat /backup/srv/app/file.txt", "scp host:/srv/app/a .", "ls /srv/app/"]) expect(title(other, "/srv/app")).toBe(other);
    expect(title("start file:///C:/work/app/docs/deep/a.html")).toBe("start file:///C:/work/app/docs/deep/a.html");
  });

  it("knows a search that found nothing from a command that failed", () => {
    const quiet = (command: string, output = "src/failed.ts:3: const error = 1") => (script: string) => foundNothing(command, script, output);
    const powershell = ["rg -n 'a;b|c' src", "cd x; rg foo | Select-Object -First 80", "git -C 'a b' grep foo", "npm test; & 'C:\\x\\y.exe'\nrg.exe foo src | Sort-Object | select -First 5",
      "rg foo src 2>&1 | Select-Object -First 9", "& rg foo 2>$null", "Get-Process akra -ErrorAction SilentlyContinue | Select-Object Id, Path"];
    expect(powershell.filter((script) => !quiet(SHELL)(script))).toEqual([]);
    expect(powershell.filter((script) => { const whole = `${SHELL}'${script.replaceAll("'", "'\"'\"'")}'`; return !quiet(whole)(whole); })).toEqual([]);
    const failures = ["npm test", "npm test | rg passed", "rg foo; exit 1", "rg foo | ForEach-Object { npm test }", "rg foo | python x.py", "node x.js && rg foo", "rg foo && node x.js", "rg foo & node x.js",
      "if ($LASTEXITCODE) { throw 'x' }; rg foo", "rg foo > C:\\nope\\out", "rg foo 2>errors.txt", "rg foo | Out-File x", "Get-Process akra", "Remove-Item x -ErrorAction SilentlyContinue", "echo 'rg foo'", ""];
    expect(failures.filter(quiet(SHELL, ""))).toEqual([]);

    // 셸에서는 찾기 하나뿐일 때만이다.
    const shell = ["rg -n 'a;b|c' src", "grep foo src 2>/dev/null", "C:/tools/rg.exe foo"];
    expect(shell.filter((script) => !quiet("/bin/zsh -lc x")(script))).toEqual([]);
    const whole = ["/bin/zsh -lc 'rg foo src'", "bash -lc \"rg 'a|b' src\"", "/bin/bash -lc 'rg '\\''a;b'\\'' src'"];
    expect(whole.filter((command) => !quiet(command)(command))).toEqual([]);
    const unknown = ["cd x; rg foo", "rg foo | head -n invalid", "npm test || rg foo", "rg foo & false", "set -o errexit\nfalse\nrg foo", "rg foo > /nope/out", "grep foo < /nope", "$(rg foo)"];
    expect(unknown.filter(quiet("/bin/zsh -lc x", ""))).toEqual([]);
    expect(["/bin/zsh -lc 'rg foo && node x.js'", `${SHELL}'rg foo; exit 1'`].filter((command) => quiet(command, "")(command))).toEqual([]);

    const errors = ["rg: nope: No such file or directory (os error 2)", "rg.exe : regex parse error", "Tests  2 failed | 3 passed", "fatal: not a git repository", "bash: line 1: /x: No such file or directory", "Select-Object: A parameter cannot be found"];
    expect(errors.filter((output) => quiet(SHELL, output)("rg foo"))).toEqual([]);
  });

  it("reads a very long command quickly", () => {
    const start = performance.now();
    for (const script of ["$a='".repeat(20_000), "function A {".repeat(5_000), "@'\n" + "x = '".repeat(20_000), "a ".repeat(50_000)]) title(script);
    for (const text of ["rg '".repeat(50_000), "rg a | ".repeat(50_000), "Get-X -EA ".repeat(20_000)]) { foundNothing(SHELL, text, "1 ".repeat(500_000)); foundNothing(SHELL, text.slice(0, 19_000), "a-a".repeat(300_000)); }
    expect(performance.now() - start).toBeLessThan(1_000);
  });
});
