// 작업 편집 창(plan 54)의 화면 시험이 같이 쓰는 동작이다.
const list = (page) => page.getByTestId("task-editor-list");

/** 목록을 읽어 고를 수 있을 때까지 기다린다. */
export const taskListReady = (page) => list(page).and(page.locator(":enabled")).waitFor({ timeout: 15_000 });

export const chosenTask = (page, id) => page.locator(`[data-testid="task-editor-row"][data-task-id="${id}"][aria-current]`);

export async function newTask(page) {
  await taskListReady(page);
  await page.getByTestId("task-editor-new").click();
}

/** 끝난 작업도 작업 ID 로 찾아 누른다. */
export async function openTask(page, id) {
  await taskListReady(page);
  const search = page.getByTestId("task-editor-search");
  await search.fill(id);
  await page.locator(`[data-testid="task-editor-row"][data-task-id="${id}"]`).click();
  await search.fill("");
}

/** 기준을 하나 더하고 확인 방법을 고른다. 새 기준은 명령으로 시작한다. */
export async function addCriterion(page, channel, scenario) {
  await page.getByTestId("task-criterion-add").click();
  const added = page.getByTestId("task-criterion").last();
  if (channel !== "command") await added.getByLabel(/확인 방법$/).selectOption(channel);
  if (scenario) await added.locator("textarea").fill(scenario);
  return added;
}

/** 저장하지 않은 내용을 버릴지 묻는 창에서 버린다. 창이 뜨지 않으면 시험이 실패한다. */
export async function discardEdits(page) {
  const confirm = page.getByTestId("confirm");
  await confirm.filter({ hasText: "저장하지 않은 내용이 있습니다" }).waitFor({ timeout: 5_000 });
  await confirm.getByRole("button", { name: "버리기", exact: true }).click();
  await confirm.waitFor({ state: "detached" });
}
