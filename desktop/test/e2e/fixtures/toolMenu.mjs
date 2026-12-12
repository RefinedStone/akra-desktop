// 고정된 도구와 더보기로 옮긴 도구에 같은 사용자 동작을 쓴다.
export async function clickTool(page, id) {
  const tool = page.getByTestId(id);
  if (!await tool.isVisible()) await page.getByTestId("tools-more").click();
  await tool.click();
}
