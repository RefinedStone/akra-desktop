import {execFile} from "node:child_process";
import {isAbsolute} from "node:path";
import {promisify} from "node:util";
import {BrowserWindow, type IpcMainInvokeEvent} from "electron";
import {requireDirectory} from "./gitStatus";
import type {GatewayLaunchContext} from "./gatewayEndpoint";
const exec=promisify(execFile);
export async function gitOperator(event:IpcMainInvokeEvent, launch:Pick<GatewayLaunchContext,"executable"|"env">, params:{cwd:unknown;action:unknown;branch:unknown}):Promise<string>{
 const owner=BrowserWindow.fromWebContents(event.sender);
 if(!owner || owner.webContents.mainFrame!==event.senderFrame)throw new Error("앱 기본 창에서 요청하십시오.");
 if(!isAbsolute(launch.executable))throw new Error("절대 경로의 Akra Gateway 설치가 필요합니다.");
 const {action,branch}=params; let args:string[];
 switch(action){case "list":case "review":args=["protect",action];break;
 case "group-preview":case "group-publish":if(typeof branch!=="string" || !branch || branch.length>255 || /[\x00-\x1f]/.test(branch))throw new Error("잘못된 묶음 인자입니다.");args=[action,branch];break;
 case "add":case "remove":case "force-push":if(typeof branch!=="string"||!branch||branch.length>255||/[\x00-\x1f]/.test(branch))throw new Error("잘못된 브랜치 이름입니다.");args=action==="force-push"?[action,"origin",branch]:["protect",action,branch];break;
 default:throw new Error("알 수 없는 Git 작업입니다.");}
 const frame=event.senderFrame; const cwd=await requireDirectory(params.cwd);
 if(owner.isDestroyed() || event.sender.isDestroyed() || event.sender.mainFrame!==frame)throw new Error("확인 요청 창이 변경되었습니다.");
 const controller=new AbortController();const cancel=()=>controller.abort();
 event.sender.once("destroyed",cancel);event.sender.once("did-start-navigation",cancel);
 try{const {stdout}=await exec(launch.executable,["git-operator",...args],{cwd,env:launch.env,windowsHide:true,timeout:180000,maxBuffer:64*1024,signal:controller.signal});return stdout.trim();}
 catch(error){const {stderr,killed}=error as {stderr?:string;killed?:boolean};
  // execFile 의 글은 실행 파일의 경로와 인자로 시작한다. 화면에는 명령이 적은 이유만 보낸다.
  throw killed?new Error("3분 안에 끝나지 않아서 멈췄습니다. 원격의 상태를 확인하십시오."):stderr?.trim()?new Error(stderr.trim()):error;}
 finally{event.sender.removeListener("destroyed",cancel);event.sender.removeListener("did-start-navigation",cancel);}
}
