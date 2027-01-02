import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { expect, it } from "vitest";

const root = fileURLToPath(new URL("../..", import.meta.url));
const read = (path: string) => readFileSync(join(root, path), "utf8");

// `npm run e2e:storage-service` is manual and compiles Rust, so a moved Rust test breaks it unnoticed.
it.each([
  ["BRIDGE", "akra-ade", "Cargo.toml", "src/composition/storage_extension/tests/desktop_bridge.rs"],
  ["CLI", "akra-outbound", "crates/outbound/Cargo.toml", "crates/outbound/src/adapter/outbound/extension_gateway_client/tests/storage_desktop_fixture.rs"],
])("the storage service runner builds the package that holds the %s test", (name, crate, manifest, source) => {
  const test = new RegExp(`^const ${name} = "([^"]+)";$`, "m").exec(read("desktop/test/e2e/fixtures/storage-service-bridge.mjs").replaceAll("\r", ""))?.[1] ?? "";
  const modules = test.split("::");
  expect(read(source)).toContain(`fn ${modules.pop()}(`);
  expect(source.replace(/^.*?src\//, "").replace(/\.rs$/, "").split("/")).toEqual(modules);
  expect(read(manifest)).toContain(`name = "${crate}"`);
  expect(read("desktop/scripts/run-storage-service-e2e.mjs")).toContain(`"-p", "${crate}"`);
});
