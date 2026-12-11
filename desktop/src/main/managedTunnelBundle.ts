import { execFile } from "node:child_process";
import { lstat, mkdir, mkdtemp, readFile, rename, rm } from "node:fs/promises";
import { dirname, join } from "node:path";
import { promisify } from "node:util";
import { archiveNamePattern, copyVerifiedRelease, releaseUrl } from "./verifiedReleaseDownload";
import { portableTunnelShell } from "./portableTunnelShell";

const execute = promisify(execFile);
const digestPattern = /^[a-f0-9]{64}$/;
const commitPattern = /^[a-f0-9]{40}$/;
const maxArchiveBytes = 200 * 1024 * 1024;

interface Receipt {
  schemaVersion: 1;
  platform: NodeJS.Platform;
  architecture: string;
  sourceCommit: string;
  sha256: string;
  bytes: number;
  source: string;
}

export interface InstalledBundle {
  artifactHome: string;
  manager: string;
  node: string;
  cli: string;
  desktopControlVersion?: 1;
  desktopManagedOwnershipVersion?: 1;
  shell?: string;
}

async function readReceipt(file: string): Promise<Receipt | null> {
  const content = await readFile(file, "utf8").catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if (content === null) return null;
  const value = JSON.parse(content) as Partial<Receipt> | null;
  if (!value || value.schemaVersion !== 1 || value.platform !== process.platform || value.architecture !== process.arch
    || typeof value.sourceCommit !== "string" || !commitPattern.test(value.sourceCommit)
    || typeof value.sha256 !== "string" || !digestPattern.test(value.sha256)
    || typeof value.bytes !== "number" || !Number.isSafeInteger(value.bytes) || value.bytes < 1 || value.bytes > maxArchiveBytes
    || typeof value.source !== "string") throw new Error("Invalid Tunnel release receipt");
  if (!archiveNamePattern.test(value.source)) releaseUrl(value.source);
  return value as Receipt;
}

function releasePaths(folder: string): InstalledBundle {
  const manager = join(folder, "manager");
  return {
    artifactHome: join(folder, "home"),
    manager,
    node: join(manager, "node", process.platform === "win32" ? "node.exe" : "node"),
    cli: join(manager, "dist", "cli.js"),
  };
}

async function verifyRelease(folder: string, receipt: Receipt): Promise<InstalledBundle> {
  const bundle = releasePaths(folder);
  const nodeEntry = process.platform === "win32" ? "manager/node/node.exe" : "manager/node/node";
  const manifest = JSON.parse(await readFile(join(folder, "bundle.json"), "utf8"));
  if (!manifest || manifest.schemaVersion !== 1 || manifest.sourceCommit !== receipt.sourceCommit
    || manifest.platform !== receipt.platform || manifest.architecture !== receipt.architecture
    || manifest.nodeEntry !== nodeEntry || manifest.managerEntry !== "manager/dist/cli.js") {
    throw new Error("Tunnel runtime manifest does not match the release");
  }
  const client = join(bundle.artifactHome, "bin", process.platform === "win32" ? "tunnel-client.exe" : "tunnel-client");
  const agent = join(bundle.artifactHome, "runtime", "cokacremote", "dist", "src", "stdio-server.js");
  const files = await Promise.all([bundle.node, bundle.cli, client, agent].map(file => lstat(file)));
  if (files.some(file => !file.isFile())) throw new Error("Tunnel runtime is incomplete");
  return {
    ...bundle,
    ...(manifest.desktopControlVersion === 1 && { desktopControlVersion: 1 }),
    ...(manifest.desktopManagedOwnershipVersion === 1 && { desktopManagedOwnershipVersion: 1 }),
  };
}

export class ManagedTunnelBundle {
  private installation: Promise<InstalledBundle> | undefined;

  constructor(private readonly receiptPath: string, private readonly store: string) {}

  async inspect(): Promise<{ state: "unavailable" | "available" | "installed"; bundle?: InstalledBundle }> {
    const receipt = await readReceipt(this.receiptPath);
    if (!receipt) return { state: "unavailable" };
    const current = await this.resolveInstalled(receipt);
    const bundle = current && await this.withShell(current, false);
    return bundle ? { state: "installed", bundle } : { state: "available" };
  }

  async installed(): Promise<InstalledBundle | undefined> {
    return (await this.inspect()).bundle;
  }

  private async withShell(bundle: InstalledBundle, install: true): Promise<InstalledBundle>;
  private async withShell(bundle: InstalledBundle, install: false): Promise<InstalledBundle | undefined>;
  private async withShell(bundle: InstalledBundle, install: boolean): Promise<InstalledBundle | undefined> {
    if (bundle.desktopControlVersion !== 1) return bundle;
    const shell = await portableTunnelShell(join(this.store, "windows-shell"), install);
    if (shell === null) return undefined;
    return shell ? { ...bundle, shell } : bundle;
  }

  private async resolveInstalled(receipt: Receipt): Promise<InstalledBundle | undefined> {
    const folder = join(this.store, receipt.sha256);
    const file = await lstat(folder).catch((error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return undefined;
      throw error;
    });
    if (!file) return undefined;
    if (!file.isDirectory()) throw new Error("Invalid Tunnel runtime location");
    return verifyRelease(folder, receipt);
  }

  install(): Promise<InstalledBundle> {
    this.installation ??= this.installRelease().finally(() => { this.installation = undefined; });
    return this.installation;
  }

  private async installRelease(): Promise<InstalledBundle> {
    const receipt = await readReceipt(this.receiptPath);
    if (!receipt) throw new Error("No Tunnel runtime release for this Desktop build");
    const current = await this.resolveInstalled(receipt);
    if (current) return this.withShell(current, true);

    await mkdir(this.store, { recursive: true, mode: 0o700 });
    const staging = await mkdtemp(join(this.store, ".stage-"));
    try {
      const archive = join(staging, "bundle.tar.gz");
      const release = join(staging, "release");
      await copyVerifiedRelease(receipt, dirname(this.receiptPath), archive);
      await mkdir(release, { mode: 0o700 });
      // Only extract the exact compressed bytes pinned by the Desktop release receipt.
      const tar = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "/usr/bin/tar";
      await execute(tar, ["-xf", archive, "-C", release], { windowsHide: true, timeout: 60_000 });
      const verified = await this.withShell(await verifyRelease(release, receipt), true);
      const destination = join(this.store, receipt.sha256);
      try {
        await rename(release, destination);
      } catch (error) {
        const concurrent = await this.resolveInstalled(receipt);
        if (!concurrent) throw error;
        return this.withShell(concurrent, true);
      }
      return { ...verified, ...releasePaths(destination) };
    } finally {
      await rm(staging, { recursive: true, force: true });
    }
  }
}
