import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import asar from "@electron/asar";
import { writeDesktopPackageSbom } from "./package-sbom.mjs";

const sha256 = (content) => createHash("sha256").update(content).digest("hex");

async function fixture(t, platform) {
  const directory = mkdtempSync(join(tmpdir(), "akra-desktop-sbom-"));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const resources = join(directory, "resources");
  const app = join(directory, "app");
  const installer = join(directory, platform === "win32" ? "Akra ADE-0.0.0-win-x64.exe" : "Akra ADE-0.0.0-arm64.dmg");
  function write(path, body) {
    const file = join(directory, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, typeof body === "string" ? body : JSON.stringify(body));
  }
  write("app/package.json", { name: "@refinedstone/akra-desktop", version: "0.0.0", dependencies: { outer: "1.0.0", "node-pty": "1.1.0" } });
  write("app/node_modules/outer/package.json", { name: "outer", version: "1.0.0", dependencies: { nested: "2.0.0" } });
  write("app/node_modules/outer/node_modules/nested/package.json", { name: "nested", version: "2.0.0" });
  write("app/node_modules/nested/package.json", { name: "nested", version: "1.0.0" });
  write("app/node_modules/node-pty/package.json", { name: "node-pty", version: "1.1.0" });
  write("app/node_modules/node-pty/addon.node", "packaged native module");
  const architecture = platform === "win32" ? "x64" : "arm64";
  const gateway = platform === "win32" ? "akra-gateway.exe" : "akra-gateway";
  const tunnel = "packaged Tunnel bundle";
  write(`resources/bin/${gateway}`, "packaged Gateway");
  write(`resources/bin/${platform === "win32" ? "akra.exe" : "akra"}`, "packaged akra CLI");
  write("resources/tunnel-runtime.tar.gz", tunnel);
  write("resources/tunnel-runtime.json", { schemaVersion: 1, platform, architecture, source: "tunnel-runtime.tar.gz",
    sourceCommit: "f".repeat(40), bytes: Buffer.byteLength(tunnel), sha256: sha256(tunnel) });
  writeFileSync(installer, "installer bytes");
  await asar.createPackageWithOptions(app, join(resources, "app.asar"), { unpackDir: "**/node-pty" });

  return { directory, installer, resources, platform, architecture, electronVersion: "45.5.0", sourceHead: "8".repeat(40) };
}

test("installer sidecars describe ASAR dependencies, unpacked native add-ons, Gateway, akra CLI and Tunnel", async (t) => {
  for (const platform of ["win32", "darwin"]) {
    const input = await fixture(t, platform);
    const document = writeDesktopPackageSbom(input);
    assert.match(document.serialNumber, /^urn:uuid:[a-f0-9]{8}-[a-f0-9]{4}-8[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/);
    assert.deepEqual(JSON.parse(readFileSync(`${input.installer}.cdx.json`)), document);
    assert.equal(document.metadata.component.hashes[0].content, sha256("installer bytes"));
    const packed = document.components.find(component => component.name === "outer");
    const pty = document.components.find(component => component.name === "node-pty");
    assert.equal(packed.properties[0].value, "app.asar/node_modules/outer/package.json");
    assert.equal(pty.properties[0].value, "app.asar.unpacked/node_modules/node-pty/package.json");
    assert.ok(document.components.some(component => component.name.endsWith("/addon.node") && component.hashes[0].content === sha256("packaged native module")));
    assert.equal(document.components.filter(component => component.name === "nested").length, 2);
    assert.deepEqual(document.dependencies.find(entry => entry.ref === packed["bom-ref"]).dependsOn,
      ["npm:node_modules/outer/node_modules/nested/package.json"]);
    assert.ok(document.components.some(component => component.name === "tunnel-runtime.tar.gz" && component.hashes[0].content === sha256("packaged Tunnel bundle")));
    assert.ok(document.components.some(component => component.name.startsWith("bin/akra-gateway") && component.hashes[0].content === sha256("packaged Gateway")));
    assert.ok(document.components.some(component => component.name === (platform === "win32" ? "bin/akra.exe" : "bin/akra") && component.hashes[0].content === sha256("packaged akra CLI")));
    assert.equal(document.compositions[0].aggregate, "incomplete");
    assert.ok(!JSON.stringify(document).includes(input.directory));
    assert.throws(() => writeDesktopPackageSbom(input), /EEXIST/);
    rmSync(`${input.installer}.cdx.json`);
    assert.deepEqual(writeDesktopPackageSbom(input), document);
    rmSync(`${input.installer}.cdx.json`);
    writeFileSync(input.installer, "changed installer bytes");
    assert.notEqual(writeDesktopPackageSbom(input).serialNumber, document.serialNumber);
  }
});

test("a changed Tunnel bundle cannot be included under the original receipt", async (t) => {
  const input = await fixture(t, "win32");
  writeFileSync(join(input.resources, "tunnel-runtime.tar.gz"), "modified Tunnel bundle");
  assert.throws(() => writeDesktopPackageSbom(input), /does not match its receipt/);
  assert.ok(!existsSync(`${input.installer}.cdx.json`));
});
