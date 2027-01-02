// `npm run scenario -- <이름> [--no-open]`: 화면 시나리오(plan 44)를 Vite 개발 서버로 연다. Gateway, main, 데몬을 쓰지 않는다.
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { createServer } from "vite";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const name = args.find((arg) => !arg.startsWith("--")) ?? "empty";
const path = `/scenario.html?scenario=${encodeURIComponent(name)}`;
const server = await createServer({
  configFile: join(desktopDir, "scenario.vite.config.mts"),
  server: { open: args.includes("--no-open") ? false : path },
});
await server.listen();
console.log(`scenario ${name}: ${server.resolvedUrls?.local[0]?.replace(/\/$/, "")}${path}`);
