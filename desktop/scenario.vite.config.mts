import { resolve } from "node:path";

import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// 화면 시나리오(plan 44)의 Vite 설정이다. root, alias, plugin 은 `electron.vite.config.mts` 의 renderer 와 같게 둔다.
// 제품 빌드(`out/renderer`)와 따로 `scenario-out/build` 에 빌드한다. `out/` 밖이다: 패키징은 `out/**` 를 넣으므로
// 시나리오 코드와 캡처가 제품 패키지에 들어가지 않는다.
export default defineConfig({
  root: resolve(import.meta.dirname, "src/renderer"),
  base: "./",
  build: {
    outDir: resolve(import.meta.dirname, "scenario-out/build"),
    emptyOutDir: true,
    rollupOptions: { input: { scenario: resolve(import.meta.dirname, "src/renderer/scenario.html") } },
  },
  resolve: {
    alias: { "shiki/langs": resolve(import.meta.dirname, "src/renderer/conversation/diffLanguages.ts") },
  },
  plugins: [react()],
});
