import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync, lstatSync } from "node:fs";
import { resolve,join } from "node:path";
import { pathToFileURL } from "node:url";
import { REPOSITORY,trackedFiles,sourcePath,manifestFor,readVerifiedReport } from "./sonar-report.mjs";

const MAX=64*1024*1024;
const assert=(condition,message)=>{if(!condition) throw new Error(message);};
const git=(args,root)=>execFileSync("/usr/bin/git",args,{cwd:root,encoding:"utf8"}).trim();
const run=(command,args,root)=>execFileSync(command,args,{cwd:root,encoding:"utf8",maxBuffer:16*1024*1024}).trim();
export const RUST_FLAGS=["--workspace","--locked","--all-features","--lcov"];
export const TS_FLAGS=["run","test","--","--coverage"];
const excluded=path=>/(?:^|\/)(?:tests|fixtures|generated)\//.test(path)||/\/tests\.rs$|\.(?:test|spec)\./.test(path);
const integer=value=>/^\d+$/.test(value)&&Number.isSafeInteger(Number(value));
const sourceInScope=(path,kind)=>kind==="rust-lcov"
  ? /^(?:src|crates|tests)\/.+\.rs$/.test(path)
  : /^desktop\/(?:src|test)\/.+\.[cm]?tsx?$/.test(path);

export function normalizeLcov(raw,{kind,root,tracked,lineCount,requireProducerTotals=false,onRustTotalsMismatch=()=>{}}) {
  assert(["rust-lcov","ts-lcov"].includes(kind),"unknown coverage kind");
  assert(Buffer.byteLength(raw)<=MAX&&!raw.includes("\0"),"invalid/oversized coverage file");
  const seen=new Set(), output=[];
  let executableLines=0;
  let current=null;
  const finish=()=>{
    assert(current,"missing source");
    assert(current.hits.size>0||(current.lf===0&&current.lh===0),"missing source or line coverage");
    const lines=current.hits.size;
    const hitLines=[...current.hits.values()].filter(count=>count>0).length;
    const hasTotals=current.lf!==undefined||current.lh!==undefined;
    if(kind==="ts-lcov"&&(requireProducerTotals||hasTotals)) {
      assert(current.lf===lines&&current.lh===hitLines,"TypeScript LCOV line totals do not match DA records");
    } else if(kind==="rust-lcov"&&hasTotals&&(current.lf!==lines||current.lh!==hitLines)) {
      // LLVM totals can count a different line population than DA. Keep DA authoritative.
      onRustTotalsMismatch();
    }
    if(!excluded(current.path)&&!(kind==="ts-lcov"&&current.path.startsWith("desktop/test/"))&&!current.path.startsWith("tests/")) {
      executableLines+=lines;
      // A type-only record has no DA lines; without LF/LH it cannot be re-verified, so it is not published.
      if(lines>0) output.push("SF:"+current.path,...current.records,"end_of_record");
    }
    current=null;
  };
  for(const text of raw.split(/\r?\n/)) {
    if(!text) continue;
    assert(text.length<=65536,"oversized coverage record");
    if(text.startsWith("TN:")) {assert(!current,"test name inside source record"); continue;}
    if(text.startsWith("SF:")) {
      assert(!current,"unterminated previous source");
      const path=sourcePath(text.slice(3),root,tracked,kind==="ts-lcov"?"desktop":"");
      assert(sourceInScope(path,kind)&&!seen.has(path),"outside scope or duplicate source");
      seen.add(path); current={path,records:[],hits:new Map(),limit:lineCount(path)};
      assert(Number.isSafeInteger(current.limit)&&current.limit>0,"invalid source line count");
      continue;
    }
    if(text==="end_of_record") {finish();continue;}
    assert(current,"record without SF");
    const at=text.indexOf(":"), key=text.slice(0,at), value=text.slice(at+1);
    assert(at>0&&!/[\u0000-\u001f]/.test(value),"invalid coverage field");
    if(key==="DA") {
      const [line,count,checksum,...rest]=value.split(",");
      assert(rest.length===0&&integer(line)&&Number(line)>0&&Number(line)<=current.limit&&integer(count)
        &&(!checksum||/^[A-Za-z0-9+/=]+$/.test(checksum))&&!current.hits.has(Number(line)),"invalid or duplicate DA");
      current.hits.set(Number(line),Number(count));
    } else if(key==="LF"||key==="LH") {
      const property=key.toLowerCase(); assert(integer(value)&&current[property]===undefined,"invalid/duplicate line totals");
      current[property]=Number(value);
      // Validate producer totals in finish(); canonical Sonar input contains DA only.
      continue;
    } else if(key==="FN"||key==="BRDA") {
      const parts=value.split(","), line=parts[0];
      assert(integer(line)&&Number(line)>0&&Number(line)<=current.limit,"function/branch line outside source");
      if(key==="BRDA") assert(parts.length===4&&integer(parts[1])&&integer(parts[2])&&(parts[3]==="-"||integer(parts[3])),"invalid BRDA");
      else assert(parts.length>=2&&parts.slice(1).join(",").length>0,"invalid FN");
    } else if(key==="FNDA") {
      const comma=value.indexOf(","); assert(comma>0&&integer(value.slice(0,comma))&&value.slice(comma+1).length>0,"invalid FNDA");
    } else if(["FNF","FNH","BRF","BRH"].includes(key)) assert(integer(value),"invalid coverage total");
    else throw new Error("unknown LCOV record type");
    current.records.push(text);
  }
  assert(!current&&output.length>0&&executableLines>0,"unterminated or empty coverage report");
  return output.join("\n")+"\n";
}
const lineCounter=root=>path=>readFileSync(join(root,path),"utf8").split(/\r?\n/).length;
function identityFor(kind,root,env) {
  assert(process.platform==="linux"&&process.arch==="x64","coverage producer must run on the Linux x64 CI host");
  const sourceSha=git(["rev-parse","HEAD"],root),sourceTreeSha=git(["rev-parse","HEAD^{tree}"],root);
  assert(env.GITHUB_REPOSITORY===REPOSITORY&&env.GITHUB_EVENT_NAME==="workflow_dispatch"&&sourceSha===env.GITHUB_SHA
    &&["refs/heads/dev","refs/heads/prerelease"].includes(env.GITHUB_REF)&&/^[1-9]\d*$/.test(env.GITHUB_RUN_ID??"")&&/^[1-9]\d*$/.test(env.GITHUB_RUN_ATTEMPT??""),"not an exact trusted manual branch run");
  execFileSync("/usr/bin/git",["diff","--quiet","HEAD","--"],{cwd:root});
  const rust=kind==="rust-lcov";
  const desktop=JSON.parse(readFileSync(join(root,"desktop","package.json"),"utf8"));
  const metadata=rust?JSON.parse(run("cargo",["metadata","--no-deps","--locked","--format-version=1"],root)):null;
  const rustc=rust?run("rustc",["-vV"],root):null;
  return {kind,repository:REPOSITORY,sourceSha,sourceTreeSha,runId:env.GITHUB_RUN_ID,runAttempt:env.GITHUB_RUN_ATTEMPT,
    workflow:".github/workflows/sonar-coverage.yml",lane:rust?"rust":"typescript",event:env.GITHUB_EVENT_NAME,ref:env.GITHUB_REF,
    scope:rust?"linux-host-workspace-all-features":"linux-desktop-vitest-unit-and-real-git",
    target:rust?/^host: (.+)$/m.exec(rustc)?.[1]:process.platform+"-"+process.arch,
    flags:rust?RUST_FLAGS:TS_FLAGS,
    toolchain:rust?{cargo:run("cargo",["--version"],root),rustc,llvmCov:run("cargo",["llvm-cov","--version"],root)}
      :{node:process.version,vitest:desktop.devDependencies.vitest,coverageV8:desktop.devDependencies["@vitest/coverage-v8"]},
    coveredPackages:rust?metadata.packages.filter(p=>metadata.workspace_members.includes(p.id)).map(p=>p.name).sort():[desktop.name],
    suites:rust?["workspace tests on Linux with all features"]:["unit","real-git"],
    excluded:["generated","fixtures","separate test files"],deferred:rust?["Windows/macOS-only code"]:["Electron E2E","Windows/macOS-only code"]};
}
export function readVerifiedCoverage(dir,expected,{root=process.cwd(),tracked=trackedFiles(root),lineCount=lineCounter(root)}={}) {
  const bytes=readVerifiedReport(dir,expected,{root,tracked});
  const normalized=normalizeLcov(bytes.toString("utf8"),{kind:expected.kind,root,tracked,lineCount});
  assert(Buffer.from(normalized).equals(bytes),"noncanonical coverage report");
  return bytes;
}
export function sealCoverage(kind,rawFile,output,root=process.cwd(),env=process.env) {
  const file=lstatSync(rawFile); assert(file.isFile()&&!file.isSymbolicLink()&&file.size<=MAX,"unsafe coverage file");
  let rustTotalsMismatches=0;
  const report=normalizeLcov(readFileSync(rawFile,"utf8"),{kind,root,tracked:trackedFiles(root),lineCount:lineCounter(root),
    requireProducerTotals:true,onRustTotalsMismatch:()=>{rustTotalsMismatches++;}});
  if(rustTotalsMismatches) console.warn("LLVM LCOV totals differ from DA in "+rustTotalsMismatches+" source records; DA retained as authoritative.");
  const identity=identityFor(kind,root,env);
  const manifest={...manifestFor(report,identity),generatedAt:new Date().toISOString()};
  mkdirSync(output,{recursive:true});
  writeFileSync(join(output,"report.lcov"),report,{flag:"wx"});
  writeFileSync(join(output,"manifest.json"),JSON.stringify(manifest,null,2)+"\n",{flag:"wx"});
  readVerifiedCoverage(output,identity,{root});
}
if(process.argv[1]&&import.meta.url===pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const [kind,raw,output]=process.argv.slice(2); assert(kind&&raw&&output,"usage: sonar-coverage.mjs <rust-lcov|ts-lcov> <raw> <output>");
    sealCoverage(kind,raw,output);
  } catch(error) {console.error("Coverage report unavailable:",error.message);process.exitCode=1;}
}
