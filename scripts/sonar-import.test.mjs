import test from "node:test";
import assert from "node:assert/strict";
import {createHash} from "node:crypto";
import {verifyRun,verifyArtifact,verifyArchive,expectedIdentity,selectReports} from "./sonar-import.mjs";
import {CLIPPY_FLAGS,REPOSITORY} from "./sonar-report.mjs";
import {TS_FLAGS} from "./sonar-coverage.mjs";
const sha="a".repeat(40),tree="b".repeat(40);
const workflow={path:".github/workflows/sonar-coverage.yml",id:25};
const run={id:51,run_attempt:2,status:"completed",conclusion:"success",path:workflow.path,workflow_id:workflow.id,repository:{full_name:REPOSITORY},head_repository:{full_name:REPOSITORY},event:"workflow_dispatch",head_branch:"dev",head_sha:sha};
const expect={runId:"51",sourceSha:sha,branch:"dev"};
const bytes=Buffer.from("zip contents");
const artifact={id:99,name:"sonar-ts-lcov-51-2-"+sha,expired:false,size_in_bytes:bytes.length,digest:"sha256:"+createHash("sha256").update(bytes).digest("hex"),workflow_run:{id:51,head_sha:sha,head_branch:"dev"}};
test("trusted exact SHA/ref/attempt only",()=>{
  assert.equal(verifyRun(run,workflow,expect),"2");
  for(const patch of [{status:"in_progress"},{conclusion:"failure"},{conclusion:"cancelled"},{event:"pull_request"},{head_sha:tree},{head_branch:"main"},{head_repository:{full_name:"fork/repo"}},{repository:{full_name:"other/repo"}},{path:".github/workflows/other.yml"},{workflow_id:26},{run_attempt:0}])assert.throws(()=>verifyRun({...run,...patch},workflow,expect));
});
test("exact artifact, digest, expiry and length",()=>{
  assert.equal(verifyArtifact([artifact],run,"ts-lcov"),artifact);
  assert.doesNotThrow(()=>verifyArchive(bytes,artifact));
  for(const a of [{...artifact,name:"sonar-ts-lcov-51-1-"+sha},{...artifact,expired:true},{...artifact,digest:null},{...artifact,size_in_bytes:80*1024*1024},{...artifact,workflow_run:{id:50,head_sha:sha,head_branch:"dev"}}])assert.throws(()=>verifyArtifact([a],run,"ts-lcov"));
  assert.throws(()=>verifyArtifact([artifact,artifact],run,"ts-lcov"));
  assert.throws(()=>verifyArchive(Buffer.alloc(bytes.length),artifact));
  assert.throws(()=>verifyArchive(Buffer.alloc(bytes.length+1),artifact));
});
test("expected contract is derived from checkout, not self-declared report",()=>{
  const checkout={sourceSha:sha,sourceTreeSha:tree,vitest:"5.1.0",coverageV8:"5.1.0",desktopName:"desktop"};
  const manifest={toolchain:{node:"v22.10.0",vitest:"5.1.0",coverageV8:"5.1.0"},scope:"wrong",flags:[],coveredPackages:[],sourceSha:tree};
  const actual=expectedIdentity("ts-lcov",manifest,run,checkout);
  assert.equal(actual.sourceSha,sha);
  assert.equal(actual.sourceTreeSha,tree);
  assert.equal(actual.scope,"linux-desktop-vitest-unit-and-real-git");
  assert.deepEqual(actual.flags,TS_FLAGS);
  assert.deepEqual(actual.coveredPackages,["desktop"]);
  assert.throws(()=>expectedIdentity("ts-lcov",{toolchain:{...manifest.toolchain,node:"v24.0.0"}},run,checkout));
  const rust={...checkout,cargo:"cargo 1.95.0",rustc:"rustc 1.95.0\nhost: x86_64-unknown-linux-gnu",host:"x86_64-unknown-linux-gnu",packages:["akra"]};
  const clippy={toolchain:{cargo:rust.cargo,rustc:rust.rustc,clippy:"clippy 0.1.95 (abcdef)"}};
  assert.deepEqual(expectedIdentity("clippy",clippy,run,rust).flags,CLIPPY_FLAGS);
  assert.throws(()=>expectedIdentity("clippy",{toolchain:{...clippy.toolchain,cargo:"cargo 1.94.0"}},run,rust));
});
test("manual inputs accept only positive run IDs",()=>{
  assert.deepEqual(selectReports({}),[]);
  assert.deepEqual(selectReports({CLIPPY_RUN_ID:"51",TS_COVERAGE_RUN_ID:"52"}),[{kind:"clippy",id:"51"},{kind:"ts-lcov",id:"52"}]);
  for(const value of ["0","-1","1;echo injected","1\n2","abc","999999999999999999999"]) assert.throws(()=>selectReports({CLIPPY_RUN_ID:value}));
});
