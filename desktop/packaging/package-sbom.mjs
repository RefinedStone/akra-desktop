import { closeSync, lstatSync, openSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { basename, dirname, join, posix, sep } from "node:path";
import asar from "@electron/asar";
import { cyclonedxSerialNumber } from "../../npm/scripts/native-release/cyclonedx.mjs";
import { readBoundedRegularFile, sha256File } from "../../npm/scripts/native-release/files.mjs";

const packageManifest = /(?:^|\/)node_modules\/(?:@[^/]+\/)?[^/]+\/package\.json$/;
const nativeFile = /\.(node|dll|exe|dylib|so)$/i;
const npmName = /^(?:@[A-Za-z0-9_.-]+\/)?[A-Za-z0-9_][A-Za-z0-9_.-]*$/;
const npmVersion = /^[0-9][A-Za-z0-9.+-]*$/;
const property = (name, value) => ({ name: `akra:${name}`, value });
const order = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

function assertRelativePath(name) {
  if (name.split("/").some((part) => !part || part === "." || part === ".." || /[\\:\x00-\x1f]/.test(part))) {
    throw new Error("Invalid path in the Electron package payload");
  }
  return name;
}

function unpackedFiles(directory, prefix = "") {
  let entries;
  try {
    if (prefix === "" && !lstatSync(directory).isDirectory()) throw new Error("Expected an unpacked ASAR directory");
    entries = readdirSync(directory, { withFileTypes: true });
  } catch (error) {
    if (prefix === "" && error.code === "ENOENT") return [];
    throw error;
  }
  return entries.flatMap((entry) => {
    const name = assertRelativePath(prefix ? `${prefix}/${entry.name}` : entry.name);
    if (entry.isDirectory()) return unpackedFiles(join(directory, entry.name), name);
    return entry.isFile() ? [name] : [];
  });
}

function manifestComponent(manifest, id, type) {
  if (!npmName.test(manifest.name ?? "") || !npmVersion.test(manifest.version ?? "")) {
    throw new Error("Packaged npm manifest has an invalid name or version");
  }
  const purl = `pkg:npm/${manifest.name.split("/").map(encodeURIComponent).join("/")}@${encodeURIComponent(manifest.version)}`;
  return { type, name: manifest.name, version: manifest.version, purl, "bom-ref": id };
}

function fileComponent(path, name) {
  return {
    type: "file", name, "bom-ref": `file:${name}`,
    hashes: [{ alg: "SHA-256", content: sha256File(path, { allowHardLinks: true }).toString("hex") }],
  };
}

function packagedNpmDependencies(manifests, path, manifest) {
  const refs = new Set();
  for (const name of Object.keys({ ...manifest.dependencies, ...manifest.optionalDependencies })) {
    if (!npmName.test(name)) continue;
    let base = posix.dirname(path);
    for (;;) {
      if (posix.basename(base) !== "node_modules") {
        const candidate = manifests.get(posix.join(base, "node_modules", name, "package.json"));
        if (candidate) {
          refs.add(candidate.component["bom-ref"]);
          break;
        }
      }
      if (base === ".") break;
      base = posix.dirname(base);
    }
  }
  return [...refs].sort();
}

export function writeDesktopPackageSbom({ installer, resources, platform, architecture, electronVersion, sourceHead }) {
  const installerName = basename(installer);
  if (!/^[A-Za-z0-9 ._+-]+\.(exe|dmg)$/.test(installerName)) throw new Error("Invalid Desktop installer name");
  const archive = join(resources, "app.asar");
  if (!lstatSync(archive).isFile()) throw new Error("Expected a regular Electron ASAR file");
  const unpackedRoot = `${archive}.unpacked`;
  const files = unpackedFiles(unpackedRoot);
  const readAsarManifest = (name) => {
    const member = name.split("/").join(sep);
    const entry = asar.statFile(archive, member, false);
    if (entry.link || entry.files || entry.unpacked) throw new Error("Expected a packed npm manifest");
    return JSON.parse(asar.extractFile(archive, member, false));
  };
  const rootManifest = readAsarManifest("package.json");
  const root = manifestComponent(rootManifest, `installer:${installerName}`, "application");
  const installerSha256 = sha256File(installer).toString("hex");
  root.hashes = [{ alg: "SHA-256", content: installerSha256 }];
  const manifests = new Map();
  for (const member of asar.listPackage(archive)) {
    const name = member.replaceAll("\\", "/").replace(/^\//, "");
    if (!packageManifest.test(name)) continue;
    assertRelativePath(name);
    const entry = asar.statFile(archive, name.split("/").join(sep), false);
    if (entry.unpacked || entry.link) continue;
    const manifest = readAsarManifest(name);
    const component = manifestComponent(manifest, `npm:${name}`, "library");
    component.properties = [property("packaged-path", `app.asar/${name}`)];
    manifests.set(name, { manifest, component });
  }
  for (const name of files.filter((file) => packageManifest.test(file))) {
    if (manifests.has(name)) throw new Error("An npm manifest is present in both Electron payloads");
    const manifest = JSON.parse(readBoundedRegularFile(join(unpackedRoot, ...name.split("/")), "unpacked npm manifest", 1024 * 1024));
    const component = manifestComponent(manifest, `npm:${name}`, "library");
    component.properties = [property("packaged-path", `app.asar.unpacked/${name}`)];
    manifests.set(name, { manifest, component });
  }

  const gatewayName = platform === "win32" ? "akra-gateway.exe" : "akra-gateway";
  const cliName = platform === "win32" ? "akra.exe" : "akra";
  const receiptName = "tunnel-runtime.json";
  const receipt = JSON.parse(readBoundedRegularFile(join(resources, receiptName), "packaged Tunnel receipt", 64 * 1024));
  if (receipt.schemaVersion !== 1 || receipt.platform !== platform || receipt.architecture !== architecture ||
      !/^[a-z0-9][a-z0-9.-]*\.tar\.gz$/i.test(receipt.source ?? "") || !/^[a-f0-9]{40}$/.test(receipt.sourceCommit ?? "")) {
    throw new Error("The packaged Tunnel receipt does not identify the package target");
  }
  const tunnelFile = join(resources, receipt.source);
  const tunnel = fileComponent(tunnelFile, receipt.source);
  if (tunnel.hashes[0].content !== receipt.sha256 || lstatSync(tunnelFile).size !== receipt.bytes) {
    throw new Error("The packaged Tunnel runtime does not match its receipt");
  }
  tunnel.properties = [property("source-commit", receipt.sourceCommit)];
  const runtime = [
    manifestComponent({ name: "electron", version: electronVersion }, "electron:framework", "framework"),
    fileComponent(archive, "app.asar"), fileComponent(join(resources, "bin", gatewayName), `bin/${gatewayName}`),
    fileComponent(join(resources, "bin", cliName), `bin/${cliName}`),
    fileComponent(join(resources, receiptName), receiptName), tunnel,
  ];
  const addons = files.filter((name) => nativeFile.test(name)).map((name) =>
    fileComponent(join(unpackedRoot, ...name.split("/")), `app.asar.unpacked/${name}`));
  const components = [...runtime, ...addons, ...[...manifests.values()].map(({ component }) => component)]
    .sort((a, b) => order(a["bom-ref"], b["bom-ref"]));
  const dependencies = [...manifests].map(([name, { manifest, component }]) => ({
    ref: component["bom-ref"], dependsOn: packagedNpmDependencies(manifests, name, manifest),
  }));
  dependencies.push({ ref: root["bom-ref"], dependsOn: [...runtime.map((entry) => entry["bom-ref"]),
    ...packagedNpmDependencies(manifests, "package.json", rootManifest)].sort() });
  dependencies.sort((a, b) => order(a.ref, b.ref));
  const metadata = [property("inventory", "electron-builder-packaged-resources"), property("installer", installerName),
    property("platform", platform), property("architecture", architecture)];
  const sourceSha = /^[a-f0-9]{40}$/.test(sourceHead ?? "") ? sourceHead : "";
  if (sourceSha) metadata.push(property("checkout-head", sourceSha));
  const document = {
    bomFormat: "CycloneDX", specVersion: "1.6", version: 1,
    serialNumber: cyclonedxSerialNumber("akra-desktop-package-sbom-v1", sourceSha, installerSha256),
    metadata: { component: root, properties: metadata }, components, dependencies,
    compositions: [{ aggregate: "incomplete", assemblies: [root["bom-ref"]] }],
  };
  const destination = `${installer}.cdx.json`;
  const descriptor = openSync(destination, "wx");
  try {
    try {
      writeFileSync(descriptor, `${JSON.stringify(document, null, 2)}\n`);
    } finally {
      closeSync(descriptor);
    }
  } catch (error) {
    rmSync(destination, { force: true });
    throw error;
  }
  return document;
}
