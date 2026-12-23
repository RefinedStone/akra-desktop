// 변경 패널의 메뉴에 있는 조작이다 (plan 49). 사람과 같이 메뉴를 열고 고른다.
const VIEW = "review-view-menu", FILE = "git-file-menu";

export async function pickView(page, item) {
  await page.getByTestId(VIEW).click();
  await page.getByTestId(item).click();
  // 모양을 바꾸는 항목은 메뉴를 닫지 않는다.
  if (await page.getByTestId(`${VIEW}-list`).isVisible()) await page.keyboard.press("Escape");
}

export const compare = (page, source) => pickView(page, `compare-${source}`);
export const refreshReview = page => pickView(page, "review-refresh");

export async function pickFile(page, row, item) {
  await row.getByTestId(FILE).click();
  await page.getByTestId(item).click();
}

/** 찾기와 줄 범위의 줄을 보인다. 이미 보이면 그대로 둔다. */
export async function openDiffTools(page, row) {
  await row.getByTestId("snapshot-diff").waitFor();
  if (!await row.getByLabel("선택 면").isVisible()) await pickFile(page, row, "git-diff-tools");
  await row.getByLabel("선택 면").waitFor();
}
