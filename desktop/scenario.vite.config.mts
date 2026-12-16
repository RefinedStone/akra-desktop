import { resolve } from "node:path";

import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// 화면 시나리오(plan 44)의 Vite 설정이다. root, alias, plugin 은 `electron.vite.config.mts` 의 renderer 와 같게 둔다.
// 제품 빌드(`out/renderer`)와 따로 `out/scenario` 에 빌드한다: 제품 번들에 시나리오 코드가 들어가지 않는다.
export default defineConfig({
  root: resolve(import.meta.dirname, "src/renderer"),
  base: "./",
  build: {
    outDir: resolve(import.meta.dirname, "out/scenario"),
    emptyOutDir: true,
    rollupOptions: { input: { scenario: resolve(import.meta.dirname, "src/renderer/scenario.html") } },
  },
  resolve: {
    alias: { "shiki/langs": resolve(import.meta.dirname, "src/renderer/conversation/diffLanguages.ts") },
  },
  plugins: [react()],
});
