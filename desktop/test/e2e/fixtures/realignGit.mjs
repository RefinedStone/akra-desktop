// Only the thread catalog is fake. Git RPC envelopes go to the Rust test's real graph and journal services.
import { clickTool } from "./toolMenu.mjs";
import assert from "node:assert/strict";
import {fixtureGit,isolatedGitEnvironment} from "./isolatedGit.ts";
import {existsSync,readFileSync,writeFileSync} from "node:fs";
import {resolve,join} from "node:path";
import {createRequire} from "node:module";
import {createInterface} from "node:readline";
import {createServer} from "node:http";
import {_electron as electron} from "playwright-core";
import * as fake from "../../fake-gateway/fakeGateway.ts";
const root=process.argv[2],repo=join(root,"repo"),desktop=resolve(".");
// Provision Electron outside these RPC pipes; its lazy installer inherits stdin/stdout on Windows.
const require=createRequire(import.meta.url);const electronDir=resolve(require.resolve("electron"),"..");
if(!existsSync(join(electronDir,"path.txt"))) throw new Error("Install the pinned Electron binary first: node node_modules/electron/install.js");
const electronPath=require("electron");
const git=(...a)=>fixtureGit(repo,["-c","user.name=QA","-c","user.email=qa@example.invalid",...a]);
const commit=(name,body)=>{writeFileSync(join(repo,name),body);git("add",name);git("commit","-qm",body);return git("rev-parse","HEAD");};
git("init","-qb","main");git("config","user.name","QA");git("config","user.email","qa@example.invalid");commit("base","old base");git("switch","-qc","feature");const feature=commit("mine","my patch");git("switch","-q","main");const base=commit("base","replacement base");git("switch","-q","feature");
// A bare remote in this fixture only. Give it a divergent replacement without invoking force-push.
const origin=join(root,"origin.git");git("init","--bare","-q",origin);git("remote","add","origin",origin);
git("push","-q","origin","feature:refs/heads/base","feature:refs/heads/feature","main:refs/heads/replacement");fixtureGit(origin,["symbolic-ref","HEAD","refs/heads/replacement"]);git("fetch","-q","origin");
fixtureGit(origin,["update-ref","refs/heads/base",base,feature]);git("fetch","-q","origin");const initial=git("show-ref");
let next=0;const pending=new Map(),inFlight=new Set(),plans=[],executes=[];
const input=createInterface({input:process.stdin});input.on("line",line=>{const {id,result,error}=JSON.parse(line);const slot=pending.get(id);if(!slot)return;pending.delete(id);if(error)slot.reject(Error(error.message));else slot.resolve(result);});
const rpc=(name,params)=>{
 const reply=new Promise((resolve,reject)=>{const id=++next;pending.set(id,{resolve,reject});process.stdout.write(JSON.stringify({id,method:"akra/git/"+name,params})+"\n");});
 inFlight.add(reply);return reply.finally(()=>inFlight.delete(reply));
};
// Electron main would spawn `akra git-operator` and its native confirmation; send that request to the Rust test instead.
const operatorServer=createServer((req,res)=>{let body="";req.on("data",c=>body+=c);req.on("end",()=>rpc("operator",JSON.parse(body)).then(t=>res.end(t),e=>{res.statusCode=500;res.end(e.message);}));});
await new Promise(r=>operatorServer.listen(0,"127.0.0.1",r));const operatorPort=operatorServer.address().port;
const operator=(action,branch)=>rpc("operator",{cwd:repo,action,branch});
const handlers=Object.fromEntries(["graph","refs","commit","plan","execute","operations","undo"].map(name=>["git"+name[0].toUpperCase()+name.slice(1),params=>{if(name==="plan")plans.push(params);if(name==="execute")executes.push(params);return rpc(name,params);} ]));
const recordings=[fake.APPROVAL_THREAD_LIST_RECORDING,fake.INTERRUPTED_TURN_RECORDING].map((source,i)=>{const file=join(root,"recording"+i+".jsonl");writeFileSync(file,readFileSync(source,"utf8").replaceAll("/work/example-app",repo.replaceAll("\\","/")));return file;});
const endpoint=fake.uniqueTestEndpoint();const gateway=await fake.startFakeGateway(endpoint,recordings,handlers);
const env={...isolatedGitEnvironment(),AKRA_GATEWAY_ENDPOINT:endpoint,AKRA_DESKTOP_HIDDEN:"1",AKRA_DESKTOP_USER_DATA:join(root,"profile")};delete env.ELECTRON_RUN_AS_NODE;
let app;try{
 app=await electron.launch({executablePath:electronPath,args:[desktop],env});const p=await app.firstWindow();p.setDefaultTimeout(16000);
 await app.evaluate(({ipcMain},port)=>{ipcMain.removeHandler("akra:git-operator");ipcMain.handle("akra:git-operator",async(_event,cwd,action,branch)=>{const r=await fetch("http://127.0.0.1:"+port,{method:"POST",body:JSON.stringify({cwd,action,branch})});const text=await r.text();if(!r.ok)throw new Error(text);return text;});},operatorPort);
 // The operator reviewed origin's Akra protection and protects this destination.
 await operator("review");await operator("add","feature");
 await p.getByTestId("connection-phase").filter({hasText:"연결됨"}).waitFor();await p.getByTestId("thread-entry").first().click();await clickTool(p, "git-graph-toggle");
 await p.getByTestId("git-status-strip").filter({hasText:"원격 base가 다시 쓰였습니다: origin/base"}).waitFor();
 const row=(sha)=>p.locator('[data-commit="'+sha+'"]');await p.getByTestId("git-pick-toggle").click();await row(feature).getByRole("checkbox").check();await row(base).click({button:"right"});await p.getByTestId("git-actions-more-list").waitFor();await p.keyboard.press("Escape");
 const more={click:async()=>{await p.getByTestId("git-actions-more").click();await p.getByTestId("git-action-arrange").click();}},inspect=p.getByTestId("git-action-remote-check"),note=(text)=>p.getByRole("status").filter({hasText:text});
 await more.click();await inspect.click();await note("원격은 바꾸지 않습니다.").filter({hasText:"feature 은(는) 보호 브랜치입니다."}).waitFor();await p.keyboard.press("Escape");
 const source=row(feature).locator(".git-ref-current");await p.getByTestId("git-commit-close").click();await source.dragTo(row(base));
 const plan=p.getByTestId("git-plan");await plan.filter({hasText:"원격은 바꾸지 않습니다."}).waitFor();assert.equal(git("show-ref"),initial);assert.equal(executes.length,0);const drag=plans.at(-1).operation;
 await p.getByTestId("git-plan-cancel").click();const keyboard=p.getByTestId("git-action-realign");await more.click();await keyboard.focus();await p.keyboard.press("Enter");await plan.waitFor();assert.deepEqual(plans.at(-1).operation,drag);assert.deepEqual(drag,{kind:"realign",base,commits:[feature]});assert.equal(executes.length,0);
 await plan.getByTestId("git-plan-line").filter({hasText:"원격은 바꾸지 않습니다."}).waitFor();
 // Unprotected: the same keyboard path now carries the reviewed lease of origin/feature.
 await p.getByTestId("git-plan-cancel").click();await operator("remove","feature");await more.click();await inspect.click();await note("를 덮어쓸 수 있습니다.").waitFor();
 // Keep the selected commit and picks while the ref poll observes a different current branch.
 // A reviewed lease belongs to the original branch, not to a new branch with the same HEAD.
 await p.evaluate(()=>Object.defineProperty(document,"visibilityState",{configurable:true,get:()=>"visible"}));
 git("switch","-qc","review-other");
 await p.getByTestId("git-graph-head").filter({hasText:"review-other"}).waitFor({state:"attached",timeout:30000});
 await note("로컬만 바꿉니다.").waitFor();
 await keyboard.focus();await p.keyboard.press("Enter");
 await plan.getByTestId("git-plan-line").filter({hasText:"원격은 바꾸지 않습니다."}).waitFor();
 assert.equal(plans.at(-1).operation.publish,undefined);assert.equal(executes.length,0);
 await p.getByTestId("git-plan-cancel").click();
 git("switch","-q","feature");git("branch","-D","review-other");
 await p.getByTestId("git-graph-head").filter({hasText:"feature"}).waitFor({state:"attached",timeout:30000});
 await more.click();await note("로컬만 바꿉니다.").waitFor();
 assert.equal(git("show-ref"),initial);
 await inspect.click();await note("를 덮어쓸 수 있습니다.").waitFor();
 await keyboard.focus();await p.keyboard.press("Enter");await plan.getByTestId("git-plan-line").filter({hasText:"를 덮어쓸 수 있습니다."}).waitFor();
 const publish=plans.at(-1).operation.publish;assert.deepEqual({...plans.at(-1).operation,publish:undefined},{...drag,publish:undefined});assert.equal(publish.branch,"feature");assert.equal(publish.sha,feature);
 await p.getByTestId("git-plan-run").click();await p.getByTestId("git-operation-undo").waitFor({timeout:90000});assert.equal(executes.length,1);assert.equal(git("rev-parse","HEAD^"),base);assert.equal(readFileSync(join(repo,"mine"),"utf8"),"my patch");assert.equal(git("rev-parse","main"),base);assert.equal(fixtureGit(origin,["rev-parse","feature"]),feature);
 const local=git("rev-parse","HEAD");await p.getByTestId("git-commit-close").click();await p.getByTestId("git-repository-menu").click();await p.getByRole("button",{name:/^작업 기록/}).click();await p.getByTestId("git-operation-log").waitFor();
 // A concurrent remote update must refuse publication without replaying the local group.
 fixtureGit(origin,["update-ref","refs/heads/feature",base,feature]);
 await p.getByRole("button",{name:"원격에도 반영…"}).click();
 await p.getByText(/로컬은 끝났습니다. 원격은 반영하지 못했거나 결과를 모릅니다./).waitFor({timeout:90000});
 assert.equal(fixtureGit(origin,["rev-parse","feature"]),base);
 assert.equal(git("rev-parse","HEAD"),local);assert.equal(executes.length,1);
 fixtureGit(origin,["update-ref","refs/heads/feature",feature,base]);
 await p.getByRole("button",{name:"원격에도 반영…"}).click();await p.getByText("원격에도 반영했습니다.",{exact:true}).waitFor({timeout:90000});assert.equal(fixtureGit(origin,["rev-parse","feature"]),local);
 await p.getByTestId("git-operation-entry").getByRole("button",{name:"되돌리기"}).click();await p.getByTestId("git-operation-notice").filter({hasText:/되돌리기 \(reset:.*\) · 완료/}).waitFor({timeout:90000});assert.equal(git("show-ref"),initial);assert.equal(fixtureGit(origin,["rev-parse","feature"]),local);
 // The branch card: nothing is picked, and one press takes every commit after the fork.
 git("remote","set-head","origin","replacement");await p.getByTestId("git-operation-log").getByRole("button",{name:"목록"}).click();await p.getByTestId("git-graph-refresh").click();
 await p.getByTestId("git-branch-distance").filter({hasText:"이 브랜치의 커밋 1개 · origin/replacement 의 새 커밋 1개"}).waitFor();
 await p.getByTestId("git-branch-move").click();await plan.waitFor();assert.deepEqual(plans.at(-1).operation,{kind:"realign",base,commits:[feature]});
 await plan.getByTestId("git-plan-line").filter({hasText:"이미 push 한 커밋 1개"}).waitFor();
 await p.getByTestId("git-plan-run").click();await p.getByTestId("git-operation-undo").waitFor({timeout:90000});
 assert.equal(git("rev-parse","HEAD^"),base);assert.equal(git("log","-1","--format=%s"),"my patch");assert.equal(readFileSync(join(repo,"mine"),"utf8"),"my patch");
 assert(!gateway.receivedMethods.includes("turn/start"));console.error("PASS forced-update hint, protected remote step excluded with reason, drag and keyboard preview, branch review isolation, stale remote lease refusal, grouped replay, SHA-lease publication, local-only undo, and the one-press move of the branch card");
}finally{if(app)await app.close();await gateway.close();operatorServer.close();
 // Closing Electron stops new requests, but Rust can still be answering the last graph refresh.
 await Promise.allSettled(inFlight);input.close();process.stdin.unref();}
