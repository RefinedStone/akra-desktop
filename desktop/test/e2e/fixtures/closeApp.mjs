// 시험이 연 창을 닫고 앱이 스스로 끝나는지 본다. playwright 의 app.close() 로 강제 종료하지 않는다.
/** 앱이 10초 안에 스스로 끝나면 true 이다. 끝나지 않으면 프로세스를 끝내고, 시험을 실패로 두고, false 를 돌려준다. */
export async function closeApp(app) {
  // 앱이 끝난 뒤의 app.process() 는 오류이다. 프로세스를 먼저 받는다.
  const child = app.process();
  const exited = new Promise((resolve) => child.once("exit", () => resolve(true)));
  // Windows 에서 playwright 는 shell 로 앱을 띄운다. child 는 shell 이므로 앱의 pid 를 앱에서 받는다.
  let pid = child.pid;
  const requestExit = async () => {
    pid = await app.evaluate(() => process.pid);
    for (const window of app.windows()) await window.close();
    // macOS 에서는 창을 모두 닫아도 앱이 남는다. 사용자처럼 종료를 요청한다.
    if (process.platform === "darwin") await app.evaluate(({ app: electronApp }) => electronApp.quit());
  };
  // 앱이 끝나면 연결이 끊겨 오류가 난다. 앱이 끝났는지는 exited 만으로 정한다.
  requestExit().catch(() => undefined);
  let timer;
  const closed = await Promise.race([exited, new Promise((resolve) => { timer = setTimeout(() => resolve(false), 10_000); })]);
  clearTimeout(timer);
  if (!closed) {
    console.error("FAIL the app exits after closing its windows");
    process.exitCode = 1;
    process.kill(pid, "SIGKILL");
    await exited;
  }
  return closed;
}
