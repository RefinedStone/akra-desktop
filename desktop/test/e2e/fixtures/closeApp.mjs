// 시험이 연 창을 닫고 앱이 스스로 끝나는지 본다. playwright 의 app.close() 로 강제 종료하지 않는다.
/** 앱이 10초 안에 스스로 끝나면 true 이다. 끝나지 않으면 프로세스를 끝내고 false 를 돌려준다. */
export async function closeApp(app) {
  // 앱이 끝난 뒤의 app.process() 는 오류이다. 프로세스를 먼저 받는다.
  const child = app.process();
  const exited = new Promise((resolve) => child.once("exit", () => resolve(true)));
  for (const window of app.windows()) await window.close();
  // macOS 에서는 창을 모두 닫아도 앱이 남는다. 사용자처럼 종료를 요청한다. 앱이 끝나면 이 호출의 연결도 끊긴다.
  if (process.platform === "darwin") await app.evaluate(({ app: electronApp }) => electronApp.quit()).catch(() => undefined);
  let timer;
  const closed = await Promise.race([exited, new Promise((resolve) => { timer = setTimeout(() => resolve(false), 10_000); })]);
  clearTimeout(timer);
  if (!closed) child.kill("SIGKILL");
  return closed;
}
