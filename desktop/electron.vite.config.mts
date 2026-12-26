import { resolve } from "node:path";

import react from "@vitejs/plugin-react";
import { defineConfig } from "electron-vite";
// @ts-expect-error -- plain ESM build script without declarations
import { newFeatures } from "./scripts/new-features.mjs";
// @ts-expect-error -- plain ESM build preflight without declarations
import { verifyTunnelCoreDependency } from "./scripts/verify-tunnel-core.mjs";

await verifyTunnelCoreDependency(import.meta.dirname);

// main 과 preload 는 CommonJS 로 빌드한다. sandbox 가 켜진 preload 는 ESM 을 쓸 수 없다.
export default defineConfig({
  main: {
    build: {
      rollupOptions: {
        input: {
          index: resolve(import.meta.dirname, "src/main/bootstrap.ts"),
          desktopMain: resolve(import.meta.dirname, "src/main/index.ts"),
          webHost: resolve(import.meta.dirname, "src/web-host/main.ts"),
          runtimeSupervisor: resolve(import.meta.dirname, "src/runtime-supervisor/main.ts"),
          browserMcp: resolve(import.meta.dirname, "src/browser-mcp/main.ts"),
          issueConfirmation: resolve(import.meta.dirname, "src/confirmation/main.ts"),
        },
      },
    },
  },
  preload: {
    build: {
      rollupOptions: {
        input: {
          index: resolve(import.meta.dirname, "src/preload/index.ts"),
          browserPageZoom: resolve(import.meta.dirname, "src/preload/browserPageZoom.ts"),
          // 로컬 복원본 창만 쓰는 preload 이다 (#2427). 일반 채널을 노출하지 않는다.
          vaultRestore: resolve(import.meta.dirname, "src/preload/vaultRestore.ts"),
        },
      },
    },
  },
  renderer: {
    root: resolve(import.meta.dirname, "src/renderer"),
    define: { __NEW_FEATURES__: JSON.stringify(newFeatures(import.meta.dirname)) },
    build: {
      rollupOptions: {
        input: {
          index: resolve(import.meta.dirname, "src/renderer/index.html"),
          // UX 블루프린트 화면이다 (`npm run blueprint`). mock 데이터만 쓴다.
          blueprint: resolve(import.meta.dirname, "src/renderer/blueprint.html"),
          // 로컬 복원본 창이다 (#2427). 본 화면의 코드와 `window.akra` 를 쓰지 않는다.
          "vault-restore": resolve(import.meta.dirname, "src/renderer/vault-restore.html"),
        },
      },
    },
    resolve: {
      // 문법 색의 언어를 목록의 것으로 줄인다 (P-12). `@pierre/diffs` 가 `shiki/langs` 에서 언어를 찾는다.
      alias: { "shiki/langs": resolve(import.meta.dirname, "src/renderer/conversation/diffLanguages.ts") },
    },
    plugins: [react()],
  },
});
