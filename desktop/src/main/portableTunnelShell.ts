import { execFile } from "node:child_process";
import { lstat, mkdir, mkdtemp, rename, rm } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";
import { copyVerifiedRelease } from "./verifiedReleaseDownload";

const execute = promisify(execFile);
const release = "https://github.com/git-for-windows/git/releases/download/v2.56.1.windows.2/";
const assets = {
  x64: { name: "PortableGit-2.56.1.2-64-bit.7z.exe", bytes: 69_576_064,
    sha256: "61c3b2828a05e801c8b0f70abfd6df3d8af8c25dfd117d96aadb28f6f326f391" },
  arm64: { name: "PortableGit-2.56.1.2-arm64.7z.exe", bytes: 66_947_504,
    sha256: "6f417e0941afd7fb2db81ffea2984bb77b8df23e595cb183bc38fb3b6d43e30e" },
};

function exists(file: string) {
  return lstat(file).then(entry => entry.isFile(), (error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return false;
    throw error;
  });
}

/** undefined keeps the normal shell, null means the portable shell still needs installation. */
export async function portableTunnelShell(store: string, install = false): Promise<string | null | undefined> {
  if (process.platform !== "win32" || process.env.AKRA_TUNNEL_SHELL?.trim()) return undefined;
  const programFiles = process.env.ProgramFiles?.trim() || "C:\\Program Files";
  if (await exists(join(programFiles, "Git", "bin", "bash.exe"))) return undefined;
  const arch = process.arch;
  if (arch !== "x64" && arch !== "arm64") throw new Error("No portable Tunnel shell for this architecture");
  const asset = assets[arch];
  const destination = join(store, asset.sha256);
  const shell = join(destination, "bin", "bash.exe");
  if (await exists(shell)) return shell;
  if (!install) return null;

  await mkdir(store, { recursive: true, mode: 0o700 });
  const stage = await mkdtemp(join(store, ".stage-"));
  try {
    const archive = join(stage, asset.name);
    await copyVerifiedRelease({ ...asset, source: release + asset.name }, stage, archive);
    // The vendor's silent self-extractor writes PortableGit next to the archive.
    await execute(archive, ["-y", "-gm2"], { cwd: stage, windowsHide: true, timeout: 90_000 });
    const extracted = join(stage, "PortableGit");
    await execute(join(extracted, "bin", "bash.exe"), ["--version"], { cwd: stage, windowsHide: true, timeout: 8_000 });
    try {
      await rename(extracted, destination);
    } catch (error) {
      if (!(await exists(shell))) throw error;
    }
    return shell;
  } finally {
    await rm(stage, { recursive: true, force: true, maxRetries: 5 });
  }
}
