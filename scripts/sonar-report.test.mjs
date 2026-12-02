import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync,writeFileSync,rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { normalizeClippy,sourcePath,manifestFor,validateIdentity,readVerifiedReport,producerWorkflow,verifySameRunClippy,CLIPPY_FLAGS,PUSH_CLIPPY_FLAGS,REPOSITORY } from "./sonar-report.mjs";
const root=process.cwd(), tracked=new Set(["src/lib.rs","crates/native/src/lib.rs"]);
const context={root,tracked,exitCode:0};
const finished=JSON.stringify({reason:"build-finished",success:true});
const record=JSON.stringify({reason:"compiler-message",package_id:"absolute private path",message:{message:"lint",level:"warning",code:{code:"clippy::example"},rendered:"human diagnostic",spans:[{file_name:"src/lib.rs",line_start:1,line_end:1,column_start:1,column_end:2,is_primary:true,text:[{text:"secret-like sample"}]}]}});
test("normalizes tracked primary spans without raw environment, snippets or rendered payload",()=>{
 const seen=[];
 const raw=[JSON.stringify({reason:"build-script-executed",env:[["SECRET","do not export"]]}),record,finished].join("\n");
 const report=normalizeClippy(raw,{...context,render:x=>seen.push(x)});
 assert.equal(seen[0],"human diagnostic");
 const result=JSON.parse(report);
 assert.equal(result.message.spans[0].file_name,"src/lib.rs");
 assert.equal(result.message.code.code,"clippy::example");
 assert.doesNotMatch(report,/SECRET|secret-like|absolute private|human diagnostic/);
});
test("successful no-finding run is complete, not fabricated coverage",()=>assert.equal(normalizeClippy(finished,context),""));
test("failed, interrupted, malformed and duplicate terminal records rejected",()=>{
 for(const raw of [record,record+"\n{}",record+"\n"+finished+"\n"+finished,"garbage",JSON.stringify({reason:"build-finished",success:false})]) assert.throws(()=>normalizeClippy(raw,context));
 assert.throws(()=>normalizeClippy(finished,{...context,exitCode:143}));
 assert.throws(()=>normalizeClippy(finished,{...context,exitCode:1}));
});
test("rejects path escape and untracked files; strips checkout prefix",()=>{
 for(const path of ["../src/lib.rs","src/../src/lib.rs","/other/src/lib.rs","src/untracked.rs","C:\\outside\\lib.rs","src//lib.rs"]) assert.throws(()=>sourcePath(path,root,tracked));
 assert.equal(sourcePath(join(root,"src/lib.rs"),root,tracked),"src/lib.rs");
});
const identity={kind:"clippy",repository:REPOSITORY,sourceSha:"a".repeat(40),sourceTreeSha:"b".repeat(40),runId:"42",runAttempt:"2",workflow:".github/workflows/native-pr-checks.yml",lane:"rust_lint",event:"workflow_dispatch",ref:"refs/heads/prerelease",scope:"workspace-tracked-rust",target:"x86_64-unknown-linux-gnu",flags:CLIPPY_FLAGS,toolchain:{rustc:"1.95.0"},coveredPackages:["akra"]};
test("requires all independently expected provenance fields",()=>{
 const manifest=manifestFor("",identity);
 validateIdentity(manifest,identity);
 for(const [key,value] of Object.entries({sourceSha:"c".repeat(40),sourceTreeSha:"d".repeat(40),runAttempt:"3",runId:"99",scope:"partial",ref:"refs/heads/main",repository:"fork/repo",target:"windows",flags:[],toolchain:{rustc:"other"},coveredPackages:[],lane:"other",event:"pull_request"})) {
  assert.throws(()=>validateIdentity(manifest,{...identity,[key]:value}),key);
 }
 assert.throws(()=>validateIdentity({...manifest,completeness:"partial"},identity));
 assert.throws(()=>validateIdentity({...manifest,exitCode:1},identity));
 assert.throws(()=>validateIdentity(manifest,{}));
});
test("exact identity and digest accepted; corrupted or missing payload rejected",()=>{
 const dir=mkdtempSync(join(tmpdir(),"sonar-report-"));
 try {
  const report=normalizeClippy(record+"\n"+finished,context);
  writeFileSync(join(dir,"report.jsonl"),report);
  writeFileSync(join(dir,"manifest.json"),JSON.stringify(manifestFor(report,identity)));
  assert.equal(readVerifiedReport(dir,identity,{root,tracked}).toString(),report);
  assert.throws(()=>readVerifiedReport(dir,{...identity,sourceSha:"c".repeat(40)}));
  writeFileSync(join(dir,"report.jsonl"),"tampered");
  assert.throws(()=>readVerifiedReport(dir,identity),/digest/);
  rmSync(join(dir,"report.jsonl"));
  assert.throws(()=>readVerifiedReport(dir,identity));
 } finally {rmSync(dir,{recursive:true,force:true});}
});
test("push producer is the Sonar workflow; dispatch producer is native CI; others rejected",()=>{
 const ref="refs/heads/dev";
 assert.equal(producerWorkflow({GITHUB_EVENT_NAME:"push",GITHUB_REF:ref,GITHUB_WORKFLOW_REF:REPOSITORY+"/.github/workflows/sonar-quality.yml@"+ref}),".github/workflows/sonar-quality.yml");
 assert.equal(producerWorkflow({GITHUB_EVENT_NAME:"workflow_dispatch",GITHUB_REF:ref,GITHUB_WORKFLOW_REF:REPOSITORY+"/.github/workflows/native-pr-checks.yml@"+ref}),".github/workflows/native-pr-checks.yml");
 for(const env of [
  {GITHUB_EVENT_NAME:"push",GITHUB_REF:ref,GITHUB_WORKFLOW_REF:REPOSITORY+"/.github/workflows/native-pr-checks.yml@"+ref},
  {GITHUB_EVENT_NAME:"push",GITHUB_REF:ref,GITHUB_WORKFLOW_REF:"fork/repo/.github/workflows/sonar-quality.yml@"+ref},
  {GITHUB_EVENT_NAME:"push",GITHUB_REF:ref,GITHUB_WORKFLOW_REF:REPOSITORY+"/.github/workflows/sonar-quality.yml@refs/heads/other"},
  {GITHUB_EVENT_NAME:"pull_request",GITHUB_REF:ref,GITHUB_WORKFLOW_REF:REPOSITORY+"/.github/workflows/sonar-quality.yml@"+ref},
 ]) assert.throws(()=>producerWorkflow(env),/untrusted producer/);
 validateIdentity(manifestFor("",{...identity,event:"push",workflow:".github/workflows/sonar-quality.yml"}),{...identity,event:"push",workflow:".github/workflows/sonar-quality.yml"});
 assert.throws(()=>validateIdentity(manifestFor("",{...identity,event:"pull_request"}),{...identity,event:"pull_request"}),/untrusted/);
});
test("same-run import is limited to push analysis",()=>{
 assert.throws(()=>verifySameRunClippy(tmpdir(),root,{GITHUB_EVENT_NAME:"pull_request"}),/push/);
 assert.throws(()=>verifySameRunClippy(tmpdir(),root,{GITHUB_EVENT_NAME:"workflow_dispatch"}),/push/);
});
test("push flags are native lint flags without -D warnings, so warnings can be sealed",()=>{
 assert.deepEqual(PUSH_CLIPPY_FLAGS,["--workspace","--locked","--all-targets","--all-features","--message-format=json"]);
 assert.deepEqual(CLIPPY_FLAGS.slice(0,PUSH_CLIPPY_FLAGS.length),PUSH_CLIPPY_FLAGS);
 assert.equal(normalizeClippy(record+"\n"+finished,context).split("\n").filter(Boolean).length,1);
});
