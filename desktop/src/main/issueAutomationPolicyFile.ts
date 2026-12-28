// 정책 파일은 main이 고정 위치를 계산한 뒤 편집기로 연다. 원문을 읽거나 파일을 만들지 않는다.
import { posix, win32 } from "node:path";
import type { IssueAutomationPolicyFileRequest } from "../shared/bridge";
import { t } from "../shared/i18n";
import { editorUrl } from "./gitStatus";
import { resolveAkraHome } from "./gatewayEndpoint";

const POLICY_FILE_NAME = "issue-automation.toml";
const MAX_PATH_CHARACTERS = 32_768;

export interface IssueAutomationPolicyPathMetadata {
  isDirectory(): boolean;
  isFile(): boolean;
  isSymbolicLink(): boolean;
}

/** 파일 시스템과 OS 열기는 주입한다. 시험은 사용자의 파일이나 편집기에 접근하지 않는다. */
export interface IssueAutomationPolicyFileAccess {
  platform: NodeJS.Platform;
  environment: Readonly<Record<string, string | undefined>>;
  lstat(path: string): Promise<IssueAutomationPolicyPathMetadata>;
  getApplicationNameForProtocol(protocol: string): string;
  openExternal(url: string): Promise<void>;
  showItemInFolder(path: string): void;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function hasOnlyKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  return Object.keys(value).every((key) => keys.includes(key));
}

function absolutePath(value: unknown, platform: NodeJS.Platform): string {
  if (typeof value !== "string" || value.length === 0 || value.length > MAX_PATH_CHARACTERS
    || /[\u0000-\u001f\u007f-\u009f]/.test(value)) {
    throw new Error(t("main.policyControl"));
  }
  if (platform !== "win32") {
    if (!posix.isAbsolute(value)) throw new Error(t("main.policyAbsolute"));
    if (value.includes("\\") || value.split("/").some((part) => part === "." || part === "..")) {
      throw new Error(t("main.policyNormalPosix"));
    }
    return posix.normalize(value);
  }
  let path = value.replaceAll("/", "\\");
  // Rust의 canonicalize가 반환하는 표준 확장 드라이브/UNC 표기는 같은 파일 경로로 비교한다.
  // 장치, named pipe, GLOBALROOT 같은 다른 namespace는 허용하지 않는다.
  if (/^\\\\\?\\UNC\\/i.test(path)) path = "\\\\" + path.slice(8);
  else if (/^\\\\\?\\[A-Za-z]:\\/.test(path)) path = path.slice(4);
  const unc = /^\\\\([^\\:]+)\\([^\\:]+)(?:\\|$)/.exec(path);
  const isUnc = unc !== null && ![".", "..", "?"].includes(unc[1]!) && ![".", ".."].includes(unc[2]!);
  if (/^\\\\[?.]\\/.test(path) || !(/^[A-Za-z]:\\/.test(path) || isUnc)) {
    throw new Error(t("main.policyDrive"));
  }
  if (path.split("\\").some((part) => part === "." || part === ".." || /[. ]$/.test(part))) {
    throw new Error(t("main.policyNormalWindows"));
  }
  return win32.normalize(path);
}

function requestFromUnknown(value: unknown, platform: NodeJS.Platform): IssueAutomationPolicyFileRequest {
  if (!isRecord(value) || !hasOnlyKeys(value, ["workspace", "scope", "expectedPath", "host"]) || !isRecord(value.host)) {
    throw new Error(t("main.policyRequestInvalid"));
  }
  if (value.host.kind === "remote") throw new Error(t("main.policyRemote"));
  if (value.host.kind !== "local" || !hasOnlyKeys(value.host, ["kind"]) || (value.scope !== "user" && value.scope !== "project")) {
    throw new Error(t("main.policyRequestInvalid"));
  }
  return {
    workspace: absolutePath(value.workspace, platform),
    expectedPath: absolutePath(value.expectedPath, platform),
    scope: value.scope,
    host: { kind: "local" },
  };
}

function userPolicyDirectory(access: IssueAutomationPolicyFileAccess): string {
  // Retain the policy editor's stricter path validation after resolving the same
  // profile as the native runtime; never fall back after an invalid override.
  const resolved = resolveAkraHome(access.platform, access.environment);
  const raw = access.environment.AKRA_HOME ?? access.environment[access.platform === "win32" ? "USERPROFILE" : "HOME"];
  // Check the raw root as well: joining the default path may remove dot segments.
  absolutePath(raw, access.platform);
  return absolutePath(resolved, access.platform);
}

function samePath(left: string, right: string, platform: NodeJS.Platform): boolean {
  return platform === "win32" ? left.toLowerCase() === right.toLowerCase() : left === right;
}

async function inspect(path: string, access: IssueAutomationPolicyFileAccess): Promise<IssueAutomationPolicyPathMetadata | null> {
  try {
    return await access.lstat(path);
  } catch (error) {
    if (isRecord(error) && error.code === "ENOENT") return null;
    throw new Error(t("main.policyUnknown"));
  }
}

function isRealDirectory(metadata: IssueAutomationPolicyPathMetadata | null): boolean {
  return metadata !== null && !metadata.isSymbolicLink() && metadata.isDirectory();
}

async function nearestExistingDirectory(path: string, access: IssueAutomationPolicyFileAccess): Promise<string> {
  const paths = access.platform === "win32" ? win32 : posix;
  let candidate = path;
  for (;;) {
    const metadata = await inspect(candidate, access);
    if (metadata !== null) {
      if (!isRealDirectory(metadata)) throw new Error(t("main.policyParentLink"));
      return candidate;
    }
    const parent = paths.dirname(candidate);
    if (parent === candidate) throw new Error(t("main.policyParentUnknown"));
    candidate = parent;
  }
}

export async function openIssueAutomationPolicyFile(input: unknown, access: IssueAutomationPolicyFileAccess): Promise<void> {
  const request = requestFromUnknown(input, access.platform);
  const paths = access.platform === "win32" ? win32 : posix;
  const directory = request.scope === "user" ? userPolicyDirectory(access) : paths.join(request.workspace, ".akra");
  const target = paths.join(directory, POLICY_FILE_NAME);
  if (!samePath(request.expectedPath, target, access.platform)) {
    throw new Error(t("main.policyDiffers"));
  }
  if (!isRealDirectory(await inspect(request.workspace, access))) {
    throw new Error(t("main.folderLink"));
  }
  // .akra/AKRA_HOME의 링크를 leaf보다 먼저 거절한다. 누락된 부모도 실제 존재하는 폴더까지만 거슬러 확인한다.
  const existingParent = await nearestExistingDirectory(directory, access);
  const leaf = await inspect(target, access);
  if (leaf !== null && (leaf.isSymbolicLink() || !leaf.isFile())) {
    throw new Error(t("main.policyLink"));
  }
  const reveal = leaf === null ? existingParent : target;
  try {
    if (access.getApplicationNameForProtocol("vscode://")) {
      await access.openExternal(editorUrl(target));
      return;
    }
  } catch {
    // 편집기 등록이 사라졌거나 실행 요청이 실패하면 검증한 파일/부모 위치를 보여 준다.
  }
  try {
    access.showItemInFolder(reveal);
  } catch {
    throw new Error(t("main.policyOpenFailed"));
  }
}
