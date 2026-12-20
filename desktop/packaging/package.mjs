import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { chmod, copyFile, cp, lstat, mkdir, mkdtemp, readFile, rename, rm, writeFile } from "node:fs/promises";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { Arch, build, Platform } from "electron-builder";
import { checkGatewayBinary } from "./gateway-binary.mjs";
import { writeDesktopPackageSbom } from "./package-sbom.mjs";

const desktop = fileURLToPath(new URL("../", import.meta.url));
const repository = resolve(desktop, "..");
const [gatewayFile, tunnelReceipt, outputDir, ...extra] = process.argv.slice(2);
if (!gatewayFile || !tunnelReceipt || !outputDir || extra.length || !process.env.npm_execpath) {
  throw new Error("Use npm run package:tunnel -- <gateway> <tunnel-runtime.json> <output-directory> (akra must sit beside the Gateway)");
}
const platform = process.platform;
const architecture = process.arch;
if ((platform !== "win32" && platform !== "darwin") || (architecture !== "x64" && architecture !== "arm64")) {
  throw new Error("Run packaging on a supported Windows or macOS machine for the package's architecture");
}

const receiptPath = resolve(tunnelReceipt);
const receiptBytes = await readFile(receiptPath);
const receipt = JSON.parse(receiptBytes.toString("utf8"));
if (!receipt || receipt.schemaVersion !== 1 || receipt.platform !== platform || receipt.architecture !== architecture
  || typeof receipt.source !== "string" || !/^[a-z0-9][a-z0-9.-]*\.tar\.gz$/i.test(receipt.source)
  || typeof receipt.sourceCommit !== "string" || !/^[a-f0-9]{40}$/.test(receipt.sourceCommit)
  || typeof receipt.sha256 !== "string" || !/^[a-f0-9]{64}$/.test(receipt.sha256)
  || !Number.isSafeInteger(receipt.bytes) || receipt.bytes < 1 || receipt.bytes > 200 * 1024 * 1024) {
  throw new Error("Expected a Tunnel receipt for this host with a local archive filename, source commit, size and checksum");
}

const archive = join(dirname(receiptPath), receipt.source);
const gateway = resolve(gatewayFile);
// Cargo builds both bins into one folder. The Gateway puts its own folder on a turn's PATH when `akra` is there (plan 45).
const cliName = platform === "win32" ? "akra.exe" : "akra";
const cli = join(dirname(gateway), cliName);
if (!(await lstat(archive)).isFile() || !(await lstat(gateway)).isFile() || !(await lstat(cli)).isFile()) {
  throw new Error("The Tunnel archive, Gateway and the akra CLI beside it must be regular files");
}
const output = resolve(outputDir);
const outputParent = dirname(output);
await mkdir(outputParent, { recursive: true });
const existingOutput = await lstat(output).then(() => true, error => {
  if (error.code === "ENOENT") return false;
  throw error;
});
if (existingOutput) throw new Error("Package output directory already exists");

const work = await mkdtemp(join(outputParent, ".akra-desktop-package-"));
try {
  const source = spawnSync("git", ["rev-parse", "HEAD"], { cwd: repository, encoding: "utf8", windowsHide: true });
  const sourceHead = source.status === 0 ? source.stdout.trim() : undefined;
  const resources = join(work, "resources");
  const gatewayName = platform === "win32" ? "akra-gateway.exe" : "akra-gateway";
  const bundledArchive = join(resources, receipt.source);
  await mkdir(join(resources, "bin"), { recursive: true });
  for (const [from, name] of [[gateway, gatewayName], [cli, cliName]]) {
    const bundled = join(resources, "bin", name);
    await copyFile(from, bundled);
    await checkGatewayBinary(bundled, platform, architecture);
    if (platform === "darwin") await chmod(bundled, 0o755);
  }
  await copyFile(archive, bundledArchive);
  const hash = createHash("sha256");
  for await (const bytes of createReadStream(bundledArchive)) hash.update(bytes);
  if (hash.digest("hex") !== receipt.sha256 || (await lstat(bundledArchive)).size !== receipt.bytes) {
    throw new Error("Tunnel archive does not match the release receipt");
  }
  await writeFile(join(resources, "tunnel-runtime.json"), receiptBytes);
  await copyFile(join(repository, "LICENSE"), join(resources, "LICENSE"));
  await cp(join(repository, "THIRD_PARTY_NOTICES"), join(resources, "THIRD_PARTY_NOTICES"), { recursive: true });
  await copyFile(join(repository, "assets", "admin", "fonts", "LICENSE-Galmuri.txt"),
    join(resources, "THIRD_PARTY_NOTICES", "Galmuri-OFL.txt"));

  const compiled = spawnSync(process.execPath, [process.env.npm_execpath, "run", "build"], { cwd: desktop, stdio: "inherit" });
  if (compiled.error) throw compiled.error;
  if (compiled.status !== 0) throw new Error("Desktop build failed");

  const dist = join(work, "dist");
  let packaged;
  const artifacts = await build({
    projectDir: desktop,
    targets: platform === "win32" ? Platform.WINDOWS.createTarget("nsis", Arch[architecture])
      : Platform.MAC.createTarget("dmg", Arch[architecture]),
    publish: "never",
    config: {
      appId: "kr.akra.ade",
      directories: { output: dist },
      files: ["out/**", "package.json"],
      extraResources: [{ from: resources, to: "." }],
      // node-pty ships native N-API binaries for supported host targets.
      npmRebuild: false,
      asarUnpack: ["node_modules/node-pty/**"],
      afterPack: ({ appOutDir, packager }) => {
        packaged = { resources: packager.getResourcesDir(appOutDir), electronVersion: packager.info.framework.version };
      },
      artifactName: "Akra ADE-${version}-${os}-${arch}.${ext}",
      nsis: { oneClick: false, perMachine: false, license: join(repository, "LICENSE") },
    },
  });
  try {
    const extension = platform === "win32" ? ".exe" : ".dmg";
    const installers = artifacts.filter(file => extname(file) === extension && dirname(resolve(file)) === dist);
    if (!packaged || installers.length !== 1) throw new Error("Expected one packaged app and installer");
    writeDesktopPackageSbom({ installer: installers[0], ...packaged, platform, architecture, sourceHead });
  } catch (error) {
    console.warn(`Desktop package SBOM unavailable: ${error.message}`);
  }
  await rename(dist, output);
  console.log(`Desktop package written to ${output}`);
} finally {
  await rm(work, { recursive: true, force: true, maxRetries: 5 });
}
