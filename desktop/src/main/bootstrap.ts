import { createRequire } from "node:module";

// The process entry points are built alongside this file; load only the selected process mode.
const loadEntry = createRequire(__filename);
const entry = process.argv.includes("--akra-tunnel-service") ? "./tunnelUserService.js"
  : process.argv.includes("--akra-web-host") ? "./webHost.js"
  : process.argv.includes("--akra-runtime-supervisor") ? "./runtimeSupervisor.js" : "./desktopMain.js";
loadEntry(entry);
