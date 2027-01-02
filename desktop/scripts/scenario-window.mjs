// 화면 시나리오(plan 44) 캡처용 Electron main 이다. 제품 main 이 아니다: IPC 처리기를 하나도 등록하지 않는다.
// 그림은 1배율이다: 캡처 도구가 `--force-device-scale-factor=1` 로 띄운다. 창에는 preload 가 없다. 그래서 renderer 는 main 으로 IPC 를 보낼 길이 없다. 외부 요청, 페이지 이동, 새 창은 막고 센다.
import { app, BrowserWindow, session } from "electron";

if (process.env.AKRA_SCENARIO_USER_DATA) app.setPath("userData", process.env.AKRA_SCENARIO_USER_DATA);

// `--dev` 일 때만 있다: Vite 개발 서버의 주소와 그 HMR WebSocket 이다.
const allowedOrigin = process.env.AKRA_SCENARIO_ORIGIN ?? null;
const allowedSocket = allowedOrigin?.replace(/^http/, "ws") ?? null;
const counts = { ipc: 0, blockedRequests: [], blockedNavigations: [], deniedWindows: [] };
globalThis.__scenarioCounts = counts;

// 빌드한 시나리오는 그 폴더의 파일만 읽는다. 다른 로컬 파일은 막는다.
const pageUrl = process.env.AKRA_SCENARIO_URL ?? "about:blank";
const fileRoot = pageUrl.startsWith("file:") ? new URL(".", pageUrl).href : null;
const local = (url) =>
  (fileRoot !== null && url.startsWith(fileRoot)) || url.startsWith("data:") || url.startsWith("blob:") || url.startsWith("devtools:") ||
  [allowedOrigin, allowedSocket].some((origin) => origin !== null && (url === origin || url.startsWith(`${origin}/`)));
const sameDocument = (url, current) => url.split("?")[0].split("#")[0] === current.split("?")[0].split("#")[0];

app.whenReady().then(() => {
  session.defaultSession.webRequest.onBeforeRequest((details, callback) => {
    const allowed = local(details.url);
    if (!allowed) counts.blockedRequests.push(details.url);
    callback({ cancel: !allowed });
  });
  const window = new BrowserWindow({
    show: false,
    width: Number(process.env.AKRA_SCENARIO_WIDTH ?? 1280),
    height: Number(process.env.AKRA_SCENARIO_HEIGHT ?? 800),
    webPreferences: { contextIsolation: true, nodeIntegration: false, sandbox: true },
  });
  window.webContents.on("ipc-message", () => { counts.ipc += 1; });
  window.webContents.on("ipc-message-sync", () => { counts.ipc += 1; });
  // 띠의 "다음 단계" 처럼 같은 문서의 주소만 바꾸는 이동은 둔다.
  window.webContents.on("will-navigate", (event, url) => {
    if (sameDocument(url, window.webContents.getURL())) return;
    event.preventDefault();
    counts.blockedNavigations.push(url);
  });
  window.webContents.setWindowOpenHandler(({ url }) => {
    counts.deniedWindows.push(url);
    return { action: "deny" };
  });
  void window.loadURL(pageUrl);
});

app.on("window-all-closed", () => app.quit());
