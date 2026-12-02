import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync, appendFileSync, lstatSync } from "node:fs";
import { join, resolve, relative } from "node:path";
import { pathToFileURL } from "node:url";
import { REPOSITORY, CLIPPY_FLAGS, readVerifiedReport } from "./sonar-report.mjs";
import { RUST_FLAGS, TS_FLAGS, readVerifiedCoverage } from "./sonar-coverage.mjs";

const requireValue=(condition,message)=>{if(!condition)throw new Error(message);};
const MAX_ZIP=72*1024*1024;
const positive=value=>/^[1-9][0-9]{0,18}$/.test(String(value));
const fullSha=value=>/^[a-f0-9]{40}$/.test(value??"");
const same=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
const coverageWorkflow=".github/workflows/sonar-coverage.yml";
const clippyWorkflow=".github/workflows/native-pr-checks.yml";
const commonExcluded=["generated","fixtures","separate test files"];
const specs={
  clippy:{workflow:clippyWorkflow,job:"Rust Lint and Architecture",lane:"rust_lint",scope:"workspace-tracked-rust",artifact:"sonar-clippy",file:"report.jsonl",property:"sonar.rust.clippyReport.reportPaths",flags:CLIPPY_FLAGS},
  "rust-lcov":{workflow:coverageWorkflow,job:"rust",lane:"rust",scope:"linux-host-workspace-all-features",artifact:"sonar-rust-lcov",file:"report.lcov",property:"sonar.rust.lcov.reportPaths",flags:RUST_FLAGS,
    suites:["workspace tests on Linux with all features"],deferred:["Windows/macOS-only code"]},
  "ts-lcov":{workflow:coverageWorkflow,job:"typescript",lane:"typescript",scope:"linux-desktop-vitest-unit-and-real-git",artifact:"sonar-ts-lcov",file:"report.lcov",property:"sonar.javascript.lcov.reportPaths",flags:TS_FLAGS,
    suites:["unit","real-git"],deferred:["Electron E2E","Windows/macOS-only code"]}
};
function specFor(kind) {requireValue(Object.hasOwn(specs,kind),"unknown report kind");return specs[kind];}
function command(name,args,root,maxBuffer=8*1024*1024) {
  return execFileSync(name,args,{cwd:root,maxBuffer,timeout:90_000,stdio:["ignore","pipe","pipe"]});
}
function jsonApi(path,root){return JSON.parse(command("gh",["api",path],root).toString("utf8"));}
export function verifyRun(run,workflow,expected) {
  requireValue(run?.status==="completed"&&run.conclusion==="success","producer workflow did not complete successfully");
  requireValue(positive(expected.runId)&&String(run.id)===String(expected.runId)&&positive(run.run_attempt),"invalid producer run/attempt");
  requireValue(run.path===workflow.path&&run.workflow_id===workflow.id,"wrong producer workflow");
  requireValue(run.repository?.full_name===REPOSITORY&&run.head_repository?.full_name===REPOSITORY,"wrong producer repository");
  requireValue(run.event==="workflow_dispatch"&&run.head_branch===expected.branch&&["dev","prerelease"].includes(expected.branch),"untrusted producer event/ref");
  requireValue(fullSha(expected.sourceSha)&&run.head_sha===expected.sourceSha,"producer source SHA mismatch");
  return String(run.run_attempt);
}
export function verifyArtifact(artifacts,run,kind) {
  const spec=specFor(kind),name=[spec.artifact,run.id,run.run_attempt,run.head_sha].join("-");
  const hits=artifacts.filter(a=>a.name===name);
  requireValue(hits.length===1,"missing or ambiguous exact-attempt artifact");
  const a=hits[0];
  requireValue(positive(a.id)&&a.expired===false&&Number.isSafeInteger(a.size_in_bytes)&&a.size_in_bytes>0&&a.size_in_bytes<=MAX_ZIP,"expired or oversized artifact");
  requireValue(/^sha256:[0-9a-f]{64}$/.test(a.digest??""),"missing archive digest");
  if(a.workflow_run) requireValue(String(a.workflow_run.id)===String(run.id)&&a.workflow_run.head_sha===run.head_sha&&a.workflow_run.head_branch===run.head_branch,"artifact run identity mismatch");
  return a;
}
export function verifyArchive(bytes,artifact) {
  requireValue(bytes.length===artifact.size_in_bytes&&bytes.length<=MAX_ZIP,"archive length mismatch");
  requireValue("sha256:"+createHash("sha256").update(bytes).digest("hex")===artifact.digest,"archive digest mismatch");
}
export function expectedIdentity(kind,manifest,run,checkout) {
  const spec=specFor(kind);
  const ts=kind==="ts-lcov";
  const toolchain=manifest?.toolchain;
  requireValue(toolchain&&typeof toolchain==="object"&&!Array.isArray(toolchain),"missing toolchain identity");
  let verifiedToolchain;
  if(ts) {
    requireValue(/^v22\.\d+\.\d+$/.test(toolchain.node??"")&&toolchain.vitest===checkout.vitest&&toolchain.coverageV8===checkout.coverageV8,"unexpected TS toolchain");
    verifiedToolchain={node:toolchain.node,vitest:checkout.vitest,coverageV8:checkout.coverageV8};
  } else {
    requireValue(toolchain.cargo===checkout.cargo&&toolchain.rustc===checkout.rustc,"unexpected Rust toolchain");
    if(kind==="clippy") {
      requireValue(/^clippy 0?1\.95\.0(?: |$)/.test(toolchain.clippy??"")||/^clippy 0\.1\.95(?: |$)/.test(toolchain.clippy??""),"unexpected Clippy version");
      verifiedToolchain={cargo:checkout.cargo,rustc:checkout.rustc,clippy:toolchain.clippy};
    } else {
      requireValue(/^cargo-llvm-cov 0\.9\.2(?: |$)/.test(toolchain.llvmCov??""),"unexpected llvm-cov version");
      verifiedToolchain={cargo:checkout.cargo,rustc:checkout.rustc,llvmCov:toolchain.llvmCov};
    }
  }
  const expected={kind,repository:REPOSITORY,sourceSha:checkout.sourceSha,sourceTreeSha:checkout.sourceTreeSha,
    runId:String(run.id),runAttempt:String(run.run_attempt),workflow:spec.workflow,lane:spec.lane,event:"workflow_dispatch",ref:"refs/heads/"+run.head_branch,
    scope:spec.scope,target:ts?"linux-x64":"x86_64-unknown-linux-gnu",flags:spec.flags,toolchain:verifiedToolchain,
    coveredPackages:ts?[checkout.desktopName]:checkout.packages};
  if(!ts) requireValue(checkout.host==="x86_64-unknown-linux-gnu","unsupported Rust host");
  if(kind!=="clippy") Object.assign(expected,{suites:spec.suites,excluded:commonExcluded,deferred:spec.deferred});
  return expected;
}
function checkoutIdentity(root,env,needRust) {
  const git=args=>command("git",args,root).toString().trim();
  const sourceSha=git(["rev-parse","HEAD"]),sourceTreeSha=git(["rev-parse","HEAD^{tree}"]);
  requireValue(env.GITHUB_REPOSITORY===REPOSITORY&&env.GITHUB_EVENT_NAME==="workflow_dispatch"&&sourceSha===env.SOURCE_SHA&&sourceSha===env.GITHUB_SHA&&["dev","prerelease"].includes(env.BASE_REF)&&env.GITHUB_REF==="refs/heads/"+env.BASE_REF,"not trusted exact branch dispatch");
  command("git",["diff","--quiet","HEAD","--"],root);
  const desk=JSON.parse(readFileSync(join(root,"desktop/package.json"),"utf8"));
  const identity={sourceSha,sourceTreeSha,desktopName:desk.name,vitest:desk.devDependencies.vitest,coverageV8:desk.devDependencies["@vitest/coverage-v8"]};
  if(needRust) {
    const m=JSON.parse(command("cargo",["metadata","--no-deps","--locked","--format-version=1"],root).toString());
    identity.packages=m.packages.filter(p=>m.workspace_members.includes(p.id)).map(p=>p.name).sort();
    identity.cargo=command("cargo",["--version"],root).toString().trim();
    identity.rustc=command("rustc",["-vV"],root).toString().trim();
    identity.host=/^host: (.+)$/m.exec(identity.rustc)?.[1];
  }
  return identity;
}
export function selectReports(env) {
  const selected=[];
  for(const [kind,key] of [["clippy","CLIPPY_RUN_ID"],["rust-lcov","RUST_COVERAGE_RUN_ID"],["ts-lcov","TS_COVERAGE_RUN_ID"]]) {
    const id=env[key]??"";
    if(id==="")continue;
    requireValue(positive(id),"invalid "+key);
    selected.push({kind,id});
  }
  return selected;
}
function retrieve({kind,id},checkout,root,env,out) {
  const spec=specFor(kind);
  const endpoint="repos/"+REPOSITORY+"/actions";
  const workflow=jsonApi(endpoint+"/workflows/"+spec.workflow.split("/").at(-1),root);
  requireValue(workflow.path===spec.workflow,"unexpected workflow path");
  const run=jsonApi(endpoint+"/runs/"+id,root);
  const attempt=verifyRun(run,workflow,{runId:id,sourceSha:checkout.sourceSha,branch:env.BASE_REF});
  const jobs=jsonApi(endpoint+"/runs/"+id+"/attempts/"+attempt+"/jobs?per_page=100",root);
  requireValue(jobs.total_count===jobs.jobs.length&&jobs.jobs.filter(j=>j.name===spec.job&&j.status==="completed"&&j.conclusion==="success").length===1,"producer job missing/failed or paginated");
  const result=jsonApi(endpoint+"/runs/"+id+"/artifacts?per_page=100",root);
  requireValue(result.total_count===result.artifacts.length,"artifact listing incomplete");
  const artifact=verifyArtifact(result.artifacts,run,kind);
  const zip=command("gh",["api",endpoint+"/artifacts/"+artifact.id+"/zip"],root,MAX_ZIP);
  verifyArchive(zip,artifact);
  const dir=join(out,kind);
  mkdirSync(dir,{recursive:false});
  const archive=join(dir,"archive.zip");
  writeFileSync(archive,zip,{flag:"wx"});
  command("python3",[join(root,"scripts/sonar-unpack-report.py"),archive,dir,spec.file],root);
  const manifestFile=join(dir,"manifest.json");
  requireValue(lstatSync(manifestFile).size<=128*1024,"oversized manifest");
  const manifest=JSON.parse(readFileSync(manifestFile,"utf8"));
  const expected=expectedIdentity(kind,manifest,run,checkout);
  if(kind==="clippy")readVerifiedReport(dir,expected,{root});
  else readVerifiedCoverage(dir,expected,{root});
  const file=join(dir,spec.file);
  const path=relative(root,file).replace(/\\/g,"/");
  // This path is generated locally from fixed directories, not taken from report content.
  requireValue(/^[A-Za-z0-9._/-]+$/.test(path),"unsafe scanner argument path");
  appendFileSync(env.GITHUB_STEP_SUMMARY,"- Verified "+kind+": run "+id+" attempt "+attempt+", exact SHA "+checkout.sourceSha+", scope "+spec.scope+"; "+manifest.fileBytes+" bytes. Scanner import requested, not yet confirmed.\n");
  return "-D"+spec.property+"="+path;
}
export function main(env=process.env,root=process.cwd()) {
  const selected=selectReports(env);
  requireValue(selected.length>0,"no reports requested");
  const checkout=checkoutIdentity(root,env,selected.some(x=>x.kind!=="ts-lcov"));
  const live=jsonApi("repos/"+REPOSITORY+"/branches/"+env.BASE_REF,root);
  requireValue(live.protected===true&&live.commit.sha===checkout.sourceSha,"branch not protected/current");
  const visibility=jsonApi("repos/"+REPOSITORY,root);
  requireValue(visibility.private===false&&visibility.visibility==="public","repository no longer public");
  // Fresh directory outside checkout, then reference it by a generated relative path.
  const out=resolve(env.RUNNER_TEMP,"akra-sonar-import");
  mkdirSync(out,{recursive:false});
  const args=selected.map(item=>retrieve(item,checkout,root,env,out));
  appendFileSync(env.GITHUB_OUTPUT,"args="+args.join(" ")+"\n");
}
if(process.argv[1]&&import.meta.url===pathToFileURL(resolve(process.argv[1])).href) {
  try{main();}catch(error){console.error("Requested Sonar report import rejected:",error.message);process.exitCode=1;}
}
