import type { CommandAction } from "../../shared/protocol/generated/v2/CommandAction";

const R = String.raw;

/**
 * 셸을 뺀 명령이다. Codex 의 `command` 는 셸의 경로부터 시작하고 (Windows 에서 150자쯤), 명령은 따옴표로 감싼 글이다.
 * `unknown` 동작 하나만 명령 전체를 그대로 준다. 다른 동작의 글은 일부일 수 있어서 쓰지 않는다.
 */
export function commandScript(command: string, actions: readonly CommandAction[] | null | undefined): string {
  const only = actions?.length === 1 ? actions[0] : undefined;
  return only?.type === "unknown" && only.command ? only.command : command;
}

const SETUP_START = R`\$(?:ErrorActionPreference|ProgressPreference|OutputEncoding|PSNativeCommandUseErrorActionPreference)\s*=|\[Console\]::\w+\s*=|\$env:\w+\s*=|Set-StrictMode\b|(?:Set|Push)-Location\b|cd\b`;
const leading = (start: string) => new RegExp(R`^(?:\s*(?:${start})(?:'[^']*'|"[^"]*"|[^;\n&'"])*(?:;|\n|&&))+`, "i");
const SETUP = leading(SETUP_START);
// 글 하나를 그대로 담는 변수이다. 폴더의 이름일 때가 많다.
const SETUP_OR_NAME = leading(R`${SETUP_START}|(?:\$\w+\s*=\s*|[A-Za-z_]\w*=)(?=(?:'[^'\n]*'|"[^"\n]*")\s*(?:;|\n|&&))|[A-Za-z_]\w*=(?=[^\s;&|"'$()\x60]+\s*(?:;|\n|&&))`);

/** 앞에 있는 글자 설정, 환경 변수, 폴더 이동을 건너뛴다. 이것만으로는 무엇을 했는지 알 수 없다. 이것만 있으면 그대로 둔다. */
export function withoutSetup(script: string): string {
  return script.replace(SETUP, "").trim() || script;
}

const POWERSHELL_TEXT = /^@(['"])[^\S\n]*\n([\s\S]*?)\n\1@[^\S\n]*\|[^\S\n]*(?:&[^\S\n]*)?([^\n;]+)/;
const SHELL_TEXT = /^([^\n]*?)(?<!<)<<(?!<)-?[^\S\n]*(['"]?)\w+\2([^\n]*)\n([\s\S]*)/;
const WRITES_FILE = /^(?:Set-Content|Add-Content|Out-File|Tee-Object|tee|cat)\b/i;
// 스크립트의 머리말이다: 가져오기, 경로나 글 하나를 담는 변수.
const PREAMBLE = /^(?:#!.*|(?:import|from)\s[^;]*(?:;|$)|(?:const|let|var)\s[^;]*\brequire\([^;]*(?:;|$)|["']use strict["'];?|set -\S+(?:;|$)|sys\.(?:path|std\w+)\.[^;]*(?:;|$)|(?:const\s+)?\w+\s*=\s*(?:[\w.]+\(\s*)?r?(?:'[^']*'|"[^"]*")\s*\)?\s*(?:;|$))\s*/;
const PYTHON_BLOCK = /^(?:def|async def|class)\s/;
const POWERSHELL_FUNCTION = /^function\s+[\w-]+\s*(?:\([^)]*\)\s*)?\{(?:[^{}]|\{[^{}]*\})*\}\s*;?\s*/i;

/** 스크립트가 하는 첫 일부터 준다. 머리말만 있으면 그대로 준다. */
function withoutPreamble(body: string): string {
  const lines: string[] = [];
  let inBlock = false;
  for (const line of body.split("\n")) {
    if (inBlock && (/^\s/.test(line) || !line.trim())) continue;
    inBlock = lines.length === 0 && PYTHON_BLOCK.test(line);
    if (inBlock) continue;
    let rest = line;
    while (lines.length === 0 && rest && PREAMBLE.test(rest)) rest = rest.replace(PREAMBLE, "");
    if (rest.trim()) lines.push(rest);
  }
  return lines.join("\n") || body.trim();
}

/** 글을 넘겨받아 실행하는 명령이다. 앞에는 넘기는 글의 표시만 있어서, 실행하는 것과 글의 첫 할 일을 보인다. */
function handedText(script: string): string {
  const [, , powershellBody, powershellTarget] = POWERSHELL_TEXT.exec(script) ?? [];
  // 파일의 이름은 표시의 앞에도 뒤에도 올 수 있다: `cat > a <<EOF`, `cat <<EOF > a`.
  const [, before, , after = "", shellBody] = SHELL_TEXT.exec(script) ?? [];
  const target = (powershellTarget ?? (before === undefined ? undefined : `${before.trim()} ${after.trim()}`))?.trim();
  if (!target) return script;
  if (WRITES_FILE.test(target)) return target;
  return `${target.split(/\s+-/)[0] ?? target} · ${withoutPreamble(powershellBody ?? shellBody ?? "")}`;
}

// 경로가 시작하는 곳이다. 주소(`https://host/srv`)나 다른 경로의 가운데는 아니다.
const PATH_START = R`(?<![^\s"'=(<>,;])`;
const WINDOWS_PATH = new RegExp(R`(["'])([A-Za-z]:[\\/][^"'\n]*)\1|${PATH_START}[A-Za-z]:[\\/][^\s"';|,)]+`, "g");

/** 긴 절대 경로는 줄을 모두 쓴다. 작업 폴더 안이면 그 뒤만, 밖이면 끝의 두 칸만 쓴다. */
function shortenPaths(text: string, cwd: string): string {
  const base = cwd.replace(/[\\/]+$/, "");
  if (base.startsWith("/")) return text.replace(new RegExp(`${PATH_START}${base.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}/(?=[^\\s"'])`, "g"), "");
  return text.replace(WINDOWS_PATH, (whole, quote: string | undefined, quoted: string | undefined) => {
    const path = quoted ?? whole;
    const same = path.toLowerCase().replaceAll("\\", "/").startsWith(`${base.toLowerCase().replaceAll("\\", "/")}/`);
    const parts = path.split(/[\\/]/).filter(Boolean);
    const short = base && same && path.length > base.length + 1 ? path.slice(base.length + 1) : parts.length > 3 ? `…/${parts.slice(-2).join("/")}` : path;
    return quote ? quote + short + quote : short;
  });
}

// 줄 하나에 보이는 것은 100자쯤이다. 긴 스크립트를 끝까지 읽지 않는다.
const TITLE_SOURCE = 20_000;

const SEARCH = /^(?:&\s*)?(?:\S*[\\/])?(?:rg|grep|findstr|git(?:\s+-C\s+\S+)?\s+grep)(?:\.exe)?\s/i;
const SILENT_LOOKUP = /^(?:Get|Test|Resolve|Select)-\w+\s.*-(?:ErrorAction|EA)\s+(?:SilentlyContinue|Ignore|0)\b/i;
// 앞의 결과를 줄이거나 다듬기만 하는 PowerShell 명령이다.
const SHAPES_OUTPUT = /^(?:(?:Select|Sort|Where|Measure|Group)-Object|Format-\w+|Out-(?:String|Host|Null)|select|where|measure|group|\?)(?:[\s{]|$)/i;
const ERROR_TEXT = /^(?:rg|grep|findstr|git|fatal|error)(?:\.exe)?\s?: |^[a-z]+-[a-z]+\s?: |os error \d|No such file or directory|Permission denied|command not found|CategoryInfo|ParserError|not recognized|ERR!|Traceback|\b[1-9]\d* (?:failed|errors?)\b/im;
const POWERSHELL = /^[^\n]{0,400}?(?:powershell|pwsh)(?:\.exe)?["']?\s+-/i;
// 셸이 실행하는 글이다. 동작이 `unknown` 이 아니면 `commandScript` 가 셸을 빼지 못한다.
const SHELL_SCRIPT = /^\S*sh\s+-\w*c\s+(['"]?)([^]*)\1\s*$/;
const POWERSHELL_SCRIPT = /^[^\n]{0,400}?\s-Command\s+(['"]?)([^]*)\1\s*$/i;

/**
 * 종료 코드 1 이 실패가 아니라 "찾은 것이 없다" 인지이다. `rg` 와 `grep` 은 찾은 것이 없으면 1 로 끝난다. 다른 것이 실패했을 수 있으면 아니다.
 * 셸(bash, zsh)에서는 찾기 하나뿐인 명령만 본다. 이은 명령에서는 무엇이 1 로 끝났는지 글로 알 수 없다.
 * PowerShell 은 마지막 문장만 종료 코드를 정한다. 찾은 결과를 `Select-Object -First` 로 줄이거나 넘기기로 한 오류(`-ErrorAction SilentlyContinue`)가 있어도 1 로 끝난다.
 */
export function foundNothing(command: string, script: string, output: string): boolean {
  if (script.length > TITLE_SOURCE || ERROR_TEXT.test(output)) return false;
  const powershell = POWERSHELL.test(command);
  const inner = script === command ? (powershell ? POWERSHELL_SCRIPT : SHELL_SCRIPT).exec(script)?.[2] : undefined;
  const unquoted = (inner ?? script)
    .replace(/'[^'\n]*'|"[^"\n]*"/g, '""').replace(/\d?>(?:&\d|\s*(?:\$null|\/dev\/null)\b)/gi, "").trim();
  if (!powershell) return SEARCH.test(unquoted) && !/[;|&<>`(){}\n]/.test(unquoted);
  const last = (unquoted.split(/;|\n|\|\|/).filter((part) => part.trim()).at(-1) ?? "").trim();
  const [first = "", ...rest] = last.split("|").map((stage) => stage.trim());
  return !/\b(?:exit|throw|return)\b/i.test(unquoted) && !/[<>&]/.test(last.slice(1))
    && (SEARCH.test(first) || SILENT_LOOKUP.test(first)) && rest.every((stage) => SHAPES_OUTPUT.test(stage));
}

/** 단계의 줄에 쓰는 명령이다. 같은 머리말로 시작하는 명령을 구분할 수 있게 한다. 전체 명령은 펼치면 보인다. */
export function commandTitle(script: string, cwd: string): string {
  const source = script.slice(0, TITLE_SOURCE).replaceAll("\r\n", "\n");
  let work = source.trim();
  for (let before = ""; before !== work;) {
    before = work;
    work = work.replace(SETUP_OR_NAME, "").replace(POWERSHELL_FUNCTION, "").trim() || work;
  }
  work = handedText(work);
  return shortenPaths((work.split("\n").find((line) => line.trim()) ?? "").trim().slice(0, 1000), cwd);
}
