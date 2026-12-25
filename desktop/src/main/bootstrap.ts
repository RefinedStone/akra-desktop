import { createRequire } from "node:module";
import { app } from "electron";

import { keepCredentialIdentity, needsUserData, prepareUserData } from "./userDataMigration";

// The process entry points are built alongside this file; load only the selected process mode.
const loadEntry = createRequire(__filename);
const entry = process.argv.includes("--akra-web-host") ? "./webHost.js"
  : process.argv.includes("--akra-runtime-supervisor") ? "./runtimeSupervisor.js" : "./desktopMain.js";
if (entry === "./desktopMain.js" && needsUserData(process.env)) {
  console.error("[akra] AKRA_DESKTOP_HIDDEN and AKRA_DESKTOP_BLUEPRINT need AKRA_DESKTOP_USER_DATA; a test must not open the data folder of the user.");
  app.exit(1);
} else if (entry !== "./desktopMain.js" || ownsUserData()) {
  loadEntry(entry);
} else {
  console.warn("[akra] Akra ADE is already running with this userData; it shows its window.");
  app.exit(0);
}

/** 앱 하나만 userData 의 설정 파일을 쓴다. 이미 열린 앱이 있으면 false 이고, 그 앱이 `second-instance` 를 받는다. */
function ownsUserData(): boolean {
  // 이전 safeStorage 암호문을 계속 풀 수 있게 OS 키 저장소 항목 이름을 고정한다 (#2588). 다른 어떤 Electron 호출보다 먼저 한다.
  void keepCredentialIdentity(app);
  // 시험용이다. 브라우저 프로필의 쿠키와 설정이 사용자의 실제 앱 데이터 폴더에 쓰이지 않게 한다. ready 전에 정해야 한다.
  // 제품명(Akra ADE)으로 바뀐 userData 위치로 이전 폴더를 한 번 옮긴다 (#2588). 못 옮기면 이전 폴더를 계속 쓴다.
  const userDataMigration = prepareUserData(app, process.env.AKRA_DESKTOP_USER_DATA);
  if (userDataMigration.kind !== "none") console.warn("[akra] userData migration", userDataMigration);
  return app.requestSingleInstanceLock();
}
