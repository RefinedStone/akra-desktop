import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync, lstatSync } from "node:fs";
import { resolve, join, relative } from "node:path";
import { pathToFileURL } from "node:url";

export const REPOSITORY = "RefinedStone/codex-exec-loop";
export const CLIPPY_FLAGS = ["--workspace","--locked","--all-targets","--all-features","--message-format=json","--","-D","warnings"];
// Push analysis records warnings instead of failing on them; with -D warnings only a zero-diagnostic report could be sealed.
export const PUSH_CLIPPY_FLAGS = CLIPPY_FLAGS.slice(0,CLIPPY_FLAGS.indexOf("--"));
const MAX_REPORT = 64 * 1024 * 1024;
const MAX_MANIFEST = 128 * 1024;
const sha = /^[a-f0-9]{40}$/;
const id = /^[1-9][0-9]*$/;
const digest = bytes => createHash("sha256").update(bytes).digest("hex");
const requireValue = (condition, message) => { if (!condition) throw new Error(message); };
const run = (command,args,root=process.cwd()) => execFileSync(command,args,{cwd:root,encoding:"utf8",maxBuffer:16*1024*1024}).trim();

export function trackedFiles(root) {
  const raw=execFileSync("git",["ls-files","--stage","-z"],{cwd:root,encoding:"utf8",maxBuffer:16*1024*1024});
  return new Set(raw.split("\0").flatMap(line=>{
    const match=/^100(?:644|755) [a-f0-9]{40} 0\t(.+)$/.exec(line);
    return match?[match[1]]:[];
  }));
}
export function sourcePath(value, root, tracked, prefix="") {
  requireValue(typeof value==="string" && value.length>0 && value.length<4096 && !/[\u0000-\u001f]/.test(value),"invalid source path");
  let path=value.replace(/\\/g,"/");
  const base=resolve(root).replace(/\\/g,"/").replace(/\/$/,"");
  if (/^(?:[a-zA-Z]:\/|\/)/.test(path)) {
    const comparable=process.platform==="win32"?path.toLowerCase():path;
    const comparableBase=process.platform==="win32"?base.toLowerCase():base;
    requireValue(comparable.startsWith(comparableBase+"/"),"source outside checkout");
    path=path.slice(base.length+1);
  }
  path=path.replace(/^\.\//,"");
  requireValue(path.split("/").every(part=>part && part!=="." && part!=="..") && !path.includes(":"),"unsafe source path");
  if(prefix && !path.startsWith(prefix+"/")) path=prefix+"/"+path;
  requireValue(tracked.has(path),"untracked or non-regular source");
  return path;
}
function boundedFile(path,max) {
  const info=lstatSync(path);
  requireValue(info.isFile()&&!info.isSymbolicLink()&&info.size<=max,"unsafe or oversized report file");
  return readFileSync(path);
}
function rustSource(path) { return /^(?:src|crates)\/.+\.rs$/.test(path) || /^tests\/.+\.rs$/.test(path); }
function spanRecord(span,root,tracked) {
  const path=sourcePath(span.file_name,root,tracked);
  requireValue(rustSource(path),"not Rust scope");
  for(const key of ["line_start","line_end","column_start","column_end"]) requireValue(Number.isSafeInteger(span[key])&&span[key]>0,"invalid diagnostic coordinate");
  requireValue(span.line_end>=span.line_start,"invalid diagnostic range");
  return {file_name:path,line_start:span.line_start,line_end:span.line_end,column_start:span.column_start,column_end:span.column_end,
    byte_start:Number.isSafeInteger(span.byte_start)?span.byte_start:0,byte_end:Number.isSafeInteger(span.byte_end)?span.byte_end:0,
    is_primary:span.is_primary===true,text:[],label:null,suggested_replacement:null,suggestion_applicability:null,expansion:null};
}
/** Cargo JSONL is local only. Never publish compiler-artifact/build-script-executed records, env, rendered snippets or absolute paths. */
export function normalizeClippy(raw, {root,tracked,exitCode,render=()=>{}}) {
  requireValue(Buffer.byteLength(raw)<=MAX_REPORT,"oversized cargo output");
  const diagnostics=[];
  let finished=0, success=false;
  for(const line of raw.split(/\r?\n/).filter(Boolean)) {
    requireValue(line.length<=1024*1024,"oversized Cargo record");
    const record=JSON.parse(line);
    requireValue(record&&typeof record.reason==="string","malformed Cargo record");
    if(record.reason==="build-finished") {
      finished++; success=record.success===true;
    }
    if(record.reason!=="compiler-message") continue;
    const msg=record.message;
    requireValue(msg&&typeof msg.message==="string"&&Array.isArray(msg.spans),"malformed compiler diagnostic");
    if(typeof msg.rendered==="string") render(msg.rendered); // same human diagnostic as existing Clippy
    if(!/^clippy::[a-z0-9_]+$/.test(msg.code?.code??"")) continue;
    if(!["warning","error"].includes(msg.level)) continue;
    const primary=msg.spans.filter(span=>span.is_primary===true);
    if(!primary.length) continue;
    let normalized;
    try { normalized=primary.map(span=>spanRecord(span,root,tracked)); }
    catch { continue; } // external/dependency or generated spans are outside declared scope
    requireValue(msg.message.length<=4096&&!/[\u0000-\u001f]/.test(msg.message),"unsafe diagnostic text");
    // Do not retain arbitrary build metadata or rendered code.
    diagnostics.push({reason:"compiler-message",message:{message:msg.message,code:{code:msg.code.code,explanation:null},level:msg.level,spans:normalized,children:[],rendered:null}});
  }
  requireValue(exitCode===0&&finished===1&&success,"Clippy failed, cancelled or incomplete");
  return diagnostics.map(record=>JSON.stringify(record)).join("\n")+(diagnostics.length?"\n":"");
}
export function manifestFor(report, identity) {
  return {schemaVersion:1,...identity,completeness:"complete",exitCode:0,fileSha256:digest(report),fileBytes:Buffer.byteLength(report)};
}
export function validateIdentity(manifest,expected) {
  requireValue(manifest?.schemaVersion===1&&manifest.completeness==="complete"&&manifest.exitCode===0,"incomplete or unknown schema");
  // Caller supplies this from an independently verified workflow run, checkout and producer contract.
  for(const key of ["kind","repository","sourceSha","sourceTreeSha","runId","runAttempt","workflow","lane","event","ref","scope","target","flags","toolchain","coveredPackages"]) {
    requireValue(Object.hasOwn(expected,key)&&Object.hasOwn(manifest,key),"missing expected/manifest "+key);
    requireValue(JSON.stringify(manifest[key])===JSON.stringify(expected[key]),"provenance mismatch: "+key);
  }
  requireValue(manifest.repository===REPOSITORY&&sha.test(manifest.sourceSha)&&sha.test(manifest.sourceTreeSha)
    &&id.test(manifest.runId)&&id.test(manifest.runAttempt)&&["workflow_dispatch","push"].includes(manifest.event)
    &&["refs/heads/dev","refs/heads/prerelease"].includes(manifest.ref),"untrusted producer");
}
export function readVerifiedReport(directory,expected,{root=process.cwd(),tracked=trackedFiles(root)}={}) {
  const dir=lstatSync(directory);
  requireValue(dir.isDirectory()&&!dir.isSymbolicLink(),"unsafe artifact directory");
  const manifest=JSON.parse(boundedFile(join(directory,"manifest.json"),MAX_MANIFEST));
  validateIdentity(manifest,expected);
  requireValue(["clippy","rust-lcov","ts-lcov"].includes(manifest.kind),"unknown report kind");
  if(manifest.kind!=="clippy") {
    for(const key of ["suites","excluded","deferred"]) {
      requireValue(Array.isArray(expected[key])&&JSON.stringify(manifest[key])===JSON.stringify(expected[key]),"coverage provenance mismatch: "+key);
    }
  }
  const report=boundedFile(join(directory,manifest.kind==="clippy"?"report.jsonl":"report.lcov"),MAX_REPORT);
  requireValue(manifest.fileBytes===report.length&&manifest.fileSha256===digest(report),"report digest/size mismatch");
  if(manifest.kind==="clippy") {
    const canonical=normalizeClippy(report.toString("utf8")+JSON.stringify({reason:"build-finished",success:true})+"\n",{root,tracked,exitCode:0});
    requireValue(Buffer.from(canonical).equals(report),"noncanonical or unsafe Clippy report");
  }
  return report;
}
const PRODUCERS={workflow_dispatch:".github/workflows/native-pr-checks.yml",push:".github/workflows/sonar-quality.yml"};
export function producerWorkflow(env) {
  const workflow=PRODUCERS[env.GITHUB_EVENT_NAME];
  requireValue(workflow&&env.GITHUB_WORKFLOW_REF===REPOSITORY+"/"+workflow+"@"+env.GITHUB_REF,"untrusted producer workflow");
  return workflow;
}
function captureIdentity(root,env) {
  const sourceSha=run("git",["rev-parse","HEAD"],root);
  const sourceTreeSha=run("git",["rev-parse","HEAD^{tree}"],root);
  requireValue(env.GITHUB_REPOSITORY===REPOSITORY&&env.GITHUB_SHA===sourceSha
    &&["refs/heads/dev","refs/heads/prerelease"].includes(env.GITHUB_REF)&&id.test(env.GITHUB_RUN_ID??"")&&id.test(env.GITHUB_RUN_ATTEMPT??""),"not trusted exact-branch validation");
  const workflow=producerWorkflow(env);
  execFileSync("git",["diff","--quiet","HEAD","--"],{cwd:root});
  const metadata=JSON.parse(run("cargo",["metadata","--no-deps","--locked","--format-version=1"],root));
  const coveredPackages=metadata.packages.filter(pkg=>metadata.workspace_members.includes(pkg.id)).map(pkg=>pkg.name).sort();
  requireValue(coveredPackages.length>0,"no workspace members");
  const rustc=run("rustc",["-vV"],root);
  return {kind:"clippy",repository:REPOSITORY,sourceSha,sourceTreeSha,runId:env.GITHUB_RUN_ID,runAttempt:env.GITHUB_RUN_ATTEMPT,
    workflow,lane:"rust_lint",event:env.GITHUB_EVENT_NAME,ref:env.GITHUB_REF,
    scope:"workspace-tracked-rust",target:/^host: (.+)$/m.exec(rustc)?.[1]??"unknown",
    flags:env.GITHUB_EVENT_NAME==="push"?PUSH_CLIPPY_FLAGS:CLIPPY_FLAGS,toolchain:{cargo:run("cargo",["--version"],root),rustc,clippy:run("cargo",["clippy","--version"],root)},coveredPackages};
}
export function sealClippy(rawFile,output,exitCode,root=process.cwd(),env=process.env) {
  const raw=boundedFile(rawFile,MAX_REPORT).toString("utf8");
  const report=normalizeClippy(raw,{root,tracked:trackedFiles(root),exitCode,render:message=>process.stderr.write(message)});
  const identity=captureIdentity(root,env);
  const manifest=manifestFor(report,identity);
  mkdirSync(output,{recursive:true});
  writeFileSync(join(output,"report.jsonl"),report,{flag:"wx"});
  writeFileSync(join(output,"manifest.json"),JSON.stringify(manifest,null,2)+"\n",{flag:"wx"});
  // Self-check digest/contract before publication; scanner must use independent expected run metadata.
  readVerifiedReport(output,identity,{root});
  if(env.GITHUB_OUTPUT) {
    // append without logging report content
    const prior=readFileSync(env.GITHUB_OUTPUT,"utf8");
    writeFileSync(env.GITHUB_OUTPUT,prior+"ready=true\n");
  }
}
/** Same-run import: the expected identity is recomputed in the consuming job, never read from the artifact. */
export function verifySameRunClippy(directory,root=process.cwd(),env=process.env) {
  requireValue(env.GITHUB_EVENT_NAME==="push","same-run import is for push analysis only");
  readVerifiedReport(directory,captureIdentity(root,env),{root});
  const path=relative(root,join(directory,"report.jsonl")).replace(/\\/g,"/");
  requireValue(/^[A-Za-z0-9._/-]+$/.test(path),"unsafe scanner argument path");
  return "-Dsonar.rust.clippyReport.reportPaths="+path;
}
if(process.argv[1]&&import.meta.url===pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const [action,rawFile,output,exitCode]=process.argv.slice(2);
    if(action==="verify-same-run") {
      requireValue(rawFile&&process.env.GITHUB_OUTPUT,"usage: verify-same-run <artifact directory>");
      const prior=readFileSync(process.env.GITHUB_OUTPUT,"utf8");
      writeFileSync(process.env.GITHUB_OUTPUT,prior+"args="+verifySameRunClippy(rawFile)+"\n");
      process.exit(0);
    }
    requireValue(action==="seal-clippy"&&rawFile&&output&&/^\d+$/.test(exitCode??""),"usage: seal-clippy <raw> <output> <exit>");
    sealClippy(rawFile,output,Number(exitCode));
  } catch(error) {
    // Report failure is supplemental. Caller preserves the original Clippy status.
    console.error("Sonar report unavailable:",error.message);
    process.exitCode=1;
  }
}
