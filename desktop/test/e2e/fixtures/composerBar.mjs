// 입력창 막대(plan 47)의 단추와 그 위에 뜨는 창을 다룬다.

/** 단추를 눌러 창을 연다. 이미 열려 있으면 그대로 둔다. */
export async function openPop(page, testId) {
  const panel = page.getByTestId(`${testId}-pop`);
  if (await panel.count() === 0) await page.getByTestId(testId).click();
  await panel.waitFor();
  return panel;
}

/** 창을 닫는다. 이미 닫혀 있으면 그대로 둔다. */
export async function closePop(page, testId) {
  const panel = page.getByTestId(`${testId}-pop`);
  if (await panel.count() > 0) await page.getByTestId(testId).click();
  await panel.waitFor({ state: "detached" });
}

export const option = (panel, value) => panel.locator(`[data-value="${value}"]`);

/** 다음 턴 설정 하나를 고르고 창을 닫는다. */
export async function pickOption(page, testId, value) {
  await option(await openPop(page, testId), value).click({ timeout: 15_000 });
  await closePop(page, testId);
}

/** "+" 의 파일과 줄 칸에서 범위를 붙인다. */
export async function attachRange(page, path, startLine, endLine) {
  const panel = await openPop(page, "composer-add");
  await panel.getByTestId("add-file-range").click();
  await panel.getByLabel("저장소 상대 경로").fill(path);
  await panel.getByLabel("시작 줄").fill(String(startLine));
  await panel.getByLabel("끝 줄").fill(String(endLine));
  await panel.getByRole("button", { name: "선택 첨부" }).click();
  await panel.waitFor({ state: "detached" });
}
