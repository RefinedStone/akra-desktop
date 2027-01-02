// 두 테마에서 그려진 화면을 잰다: 단추와 접힌 줄은 24px 이상이고, 세그먼트에서 고른 칸은 이웃보다 밝다. 토큰 시험은 사용처를 보지 못한다.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const fake = await import(pathToFileURL(join(desktop, "test/fake-gateway/fakeGateway.ts")).href);
const userData = await mkdtemp(join(tmpdir(), "akra-drawn-controls-"));
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.APPROVAL_TURN_RECORDING]);
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(userData, "data") };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktop, ...(process.env.CI ? ["--no-sandbox"] : [])], env });

/** 작은 단추의 이름과, 이웃보다 밝지 않은 고른 칸의 이름을 준다. */
function faults(theme) {
  document.documentElement.dataset.theme = theme;
  const shown = (element) => element.checkVisibility({ visibilityProperty: true }) && element.getBoundingClientRect().width > 0;
  const small = [...document.querySelectorAll("button, summary")].filter((element) => {
    const { width, height } = element.getBoundingClientRect();
    // 글줄 안의 링크는 예외이다 (WCAG 2.5.8).
    return shown(element) && getComputedStyle(element).display !== "inline" && !element.matches(".akra-reference-link") && (width < 23.9 || height < 23.9);
  }).map((element) => `${element.className || element.dataset.testid} ${element.textContent.slice(0, 20)}`);
  /** 불투명한 바탕을 만날 때까지 겹친 색을 화면이 그리는 대로 섞은 밝기이다. */
  const light = (element) => {
    const layers = [];
    for (let at = element; at; at = at.parentElement) layers.unshift(getComputedStyle(at).backgroundColor);
    const canvas = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
    for (const color of layers) { canvas.fillStyle = color; canvas.fillRect(0, 0, 1, 1); }
    const [red, green, blue] = canvas.getImageData(0, 0, 1, 1).data;
    return red + green + blue;
  };
  const chosen = [...document.querySelectorAll(".segmented button.selected")].filter(shown);
  const dim = chosen.filter((element) => light(element) <= light(element.parentElement)).map((element) => element.textContent);
  return { small, dim, chosen: chosen.length };
}

try {
  const page = await app.firstWindow();
  await page.addStyleTag({ content: "* { transition: none !important; }" });
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("approval").waitFor({ timeout: 15_000 });
  const measure = async (place, segments) => {
    for (const theme of ["light", "dark"]) {
      const { small, dim, chosen } = await page.evaluate(faults, theme);
      assert.ok(chosen >= segments, `${place}: ${chosen} segments`);
      assert.deepEqual({ small, dim }, { small: [], dim: [] }, `${place}, ${theme}`);
    }
    console.log(`PASS the controls of ${place} are large enough and show the choice`);
  };
  await measure("a thread", 1);
  await page.getByTestId("settings-open").click();
  await page.getByTestId("settings-theme").waitFor();
  await measure("the settings", 3);
} finally {
  await app.close().catch(() => undefined);
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5 });
}
