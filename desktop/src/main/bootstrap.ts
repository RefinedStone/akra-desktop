import { createRequire } from "node:module";

// Both entries are built alongside this file; load only the selected process mode.
const loadEntry = createRequire(__filename);
loadEntry(process.argv.includes("--akra-tunnel-service") ? "./tunnelUserService.js" : "./desktopMain.js");
