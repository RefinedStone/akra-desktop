import {execFile} from "node:child_process";
import {isAbsolute} from "node:path";
import {promisify} from "node:util";
import {BrowserWindow, type IpcMainInvokeEvent} from "electron";
import { t } from "../shared/i18n";
import {requireDirectory} from "./gitStatus";
import type {GatewayLaunchContext} from "./gatewayEndpoint";
const exec=promisify(execFile);
export async function gitOperator(event:IpcMainInvokeEvent, launch:Pick<GatewayLaunchContext,"executable"|"env">, params:{cwd:unknown;action:unknown;branch:unknown}):Promise<string>{
 const owner=BrowserWindow.fromWebContents(event.sender);
 if(!owner || owner.webContents.mainFrame!==event.senderFrame)throw new Error(t("main.askMainWindow"));
 if(!isAbsolute(launch.executable))throw new Error(t("main.needGateway"));
 const {action,branch}=params; let args:string[];
 switch(action){case "list":case "review":args=["protect",action];break;
 case "group-preview":case "group-publish":if(typeof branch!=="string" || !branch || branch.length>255 || /[\x00-\x1f]/.test(branch))throw new Error(t("main.groupInvalid"));args=[action,branch];break;
 case "add":case "remove":case "force-push":if(typeof branch!=="string"||!branch||branch.length>255||/[\x00-\x1f]/.test(branch))throw new Error(t("main.branchArgument"));args=action==="force-push"?[action,"origin",branch]:["protect",action,branch];break;
 default:throw new Error(t("main.gitActionUnknown"));}
 const frame=event.senderFrame; const cwd=await requireDirectory(params.cwd);
 if(owner.isDestroyed() || event.sender.isDestroyed() || event.sender.mainFrame!==frame)throw new Error(t("main.confirmWindowChanged"));
 const controller=new AbortController();const cancel=()=>controller.abort();
 event.sender.once("destroyed",cancel);event.sender.once("did-start-navigation",cancel);
 try{const {stdout}=await exec(launch.executable,["git-operator",...args],{cwd,env:launch.env,windowsHide:true,timeout:180000,maxBuffer:64*1024,signal:controller.signal});return stdout.trim();}
 catch(error){const {stderr,killed}=error as {stderr?:string;killed?:boolean};
  // execFile 의 글은 실행 파일의 경로와 인자로 시작한다. 화면에는 명령이 적은 이유만 보낸다.
  throw killed?new Error(t("main.gitTimeout3")):stderr?.trim()?new Error(stderr.trim()):error;}
 finally{event.sender.removeListener("destroyed",cancel);event.sender.removeListener("did-start-navigation",cancel);}
}
