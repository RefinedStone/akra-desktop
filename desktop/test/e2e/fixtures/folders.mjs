/** 지어낸 폴더도 이 PC 에 있다고 답하게 한다. 새 대화의 폴더 목록은 지워진 폴더를 권하지 않는다. */
export async function everyFolderExists(app, page) {
  await app.evaluate(({ ipcMain }) => {
    ipcMain.removeHandler("akra:folder-exists");
    ipcMain.handle("akra:folder-exists", () => true);
  });
  // 이미 읽은 답은 창으로 돌아올 때 다시 읽는다.
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
}
