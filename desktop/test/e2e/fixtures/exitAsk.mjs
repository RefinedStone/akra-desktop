/** 창을 닫거나(`close`) 화면을 새로 고칠 때(`reload`) 앱이 묻는 글이다. 묻지 않았으면 null 이다. 답은 언제나 취소이므로, 물을 것이 있을 때만 부른다. */
export const exitAsk = (app, kind) => app.evaluate(({ BrowserWindow, dialog, Menu }, how) => {
  const show = dialog.showMessageBoxSync;
  let asked = null;
  dialog.showMessageBoxSync = (...args) => { asked = `${args.at(-1).message}\n${args.at(-1).detail ?? ""}`; return args.at(-1).cancelId; };
  const [window] = BrowserWindow.getAllWindows();
  if (how === "close") window.close();
  else Menu.getApplicationMenu().getMenuItemById("reload").click(undefined, window);
  dialog.showMessageBoxSync = show;
  return asked;
}, kind);
