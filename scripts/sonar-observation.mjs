import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { REPOSITORY } from "./sonar-report.mjs";

const activation="2026-12-02T04:33:43Z";
const seconds=(a,b)=>{const x=(Date.parse(b)-Date.parse(a))/1000;return Number.isFinite(x)&&x>=0?x:null;};
const source=run=>run.head_repository?.full_name===REPOSITORY&&run.repository?.full_name===REPOSITORY&&/^[a-f0-9]{40}$/.test(run.head_sha??"");
const prNumber=run=>run.event==="pull_request"&&run.pull_requests?.length===1?run.pull_requests[0].number:null;
const target=run=>run.event==="pull_request"?(run.pull_requests?.length===1?run.pull_requests[0].base.ref:null):run.head_branch;
const key=run=>[run.event,prNumber(run),run.head_branch,run.head_sha,target(run)].join("|");
export function latestRuns(runs) {
  const byKey=new Map();
  for(const run of runs.filter(source)){
    const previous=byKey.get(key(run));
    if(!previous||Date.parse(run.created_at)>Date.parse(previous.created_at)||
      (run.id===previous.id&&run.run_attempt>previous.run_attempt))byKey.set(key(run),run);
  }
  return [...byKey.values()];
}
// Retain each run's latest attempt before classifying source vs metadata events.
function latestAttempts(runs) {
  const byId=new Map();
  for(const run of runs.filter(source)){
    const previous=byId.get(run.id);
    if(!previous||run.run_attempt>previous.run_attempt)byId.set(run.id,run);
  }
  return [...byId.values()];
}
const job=(jobs,name)=>jobs.find(j=>j.name===name);
const chronological=(a,b)=>a.createdAt.localeCompare(b.createdAt)||a.id-b.id;
const samePRSource=(a,b)=>a.event==="pull_request"&&b.event==="pull_request"&&
  a.pr===b.pr&&a.sourceSha===b.sourceSha&&a.headBranch===b.headBranch&&a.target===b.target;
// GitHub's workflow-run API does not expose the pull_request action. Read only
// the timestamped runner env lines of the exact attempt's trusted job log.
// Never retain or print the log; absent or conflicting values fail closed.
function logHasEnv(log,expected) {
  const values=new Map(Object.keys(expected).map(k=>[k,new Set()]));
  for(const match of log.matchAll(/^\d{4}-\d{2}-\d{2}T\S+Z {3}([A-Z_]+): ([^\r\n]*)\r?$/gm))
    values.get(match[1])?.add(match[2]);
  return Object.entries(expected).every(([k,v])=>values.get(k).size===1&&values.get(k).has(v));
}
function readJobLog(job,loadLog) {
  if(!Number.isSafeInteger(job?.id))return null;
  try { return loadLog("repos/"+REPOSITORY+"/actions/jobs/"+job.id+"/logs"); }
  catch { return null; }
}
function metadataSkip(run,jobs,loadLog) {
  const skipped=job(jobs,"Sonar eligibility (skipped)");
  if(run.event!=="pull_request"||run.conclusion!=="success"||
     job(jobs,"Sonar Scan (advisory)")?.conclusion!=="skipped"||
     skipped?.conclusion!=="success"||
     !skipped.steps?.some(s=>s.name==="Record eligibility skip"&&s.conclusion==="success"))return "not-applicable";
  const log=readJobLog(skipped,loadLog);
  if(typeof log!=="string")return "unavailable";
  const base=target(run);
  const modes=base==="dev"?["multi"]:base==="prerelease"?["free","multi"]:[];
  return modes.some(MODE=>logHasEnv(log,{METADATA_ONLY:"true",MODE,TARGET:base,PRIVATE:"false",FORK:"false",DRAFT:"false",BOT:"false"}))?"confirmed":"not-confirmed";
}
function sampleRun(run,jobs,kind) {
  const primary=job(jobs,kind==="sonar"?"Sonar Scan (advisory)":"Dev Gate");
  const scan=primary?.steps?.find(s=>s.name==="Submit Sonar analysis");
  const observed=run.status==="completed"&&primary?.status==="completed"&&primary.conclusion==="success"&&
    (kind!=="sonar"||scan?.conclusion==="success");
  // The run's creation timestamp belongs to attempt 1, not a later rerun.
  // Exact rerun queue/wall latency is unavailable here; do not inflate it.
  const latencyStart=run.run_attempt===1?run.created_at:null;
  const active=jobs.filter(j=>j.status==="completed"&&j.conclusion!=="skipped");
  const durations=active.map(j=>seconds(j.started_at,j.completed_at));
  // A dependent job starts after its prerequisites, not just after runner queueing.
  // The first actual job start is only a run-level scheduling-delay proxy.
  const started=active.filter(j=>j.conclusion==="success"||j.steps?.some(s=>s.started_at&&s.conclusion!=="skipped"));
  const startDelays=latencyStart?started.map(j=>seconds(latencyStart,j.started_at)).filter(Number.isFinite):[];
  const lane=name=>job(jobs,name)?.conclusion??"unknown";
  return {id:run.id,attempt:run.run_attempt,url:run.html_url,event:run.event,pr:prNumber(run),target:target(run),sourceSha:run.head_sha,headBranch:run.head_branch,
    createdAt:run.created_at,cohort:Date.parse(run.created_at)<Date.parse(activation)?"before":"after",
    status:run.status,conclusion:run.conclusion,primary:primary?.conclusion??null,observed,
    jobSeconds:observed?seconds(primary.started_at,primary.completed_at):null,
    queueSeconds:null,
    firstJobStartDelaySeconds:startDelays.length?Math.min(...startDelays):null,
    primaryStartDelaySeconds:primary&&latencyStart&&started.includes(primary)?seconds(latencyStart,primary.started_at):null,
    primaryJobCreatedToStartedSeconds:started.includes(primary)?seconds(primary.created_at,primary.started_at):null,
    wallSeconds:observed&&latencyStart?seconds(latencyStart,primary.completed_at):null,
    submissionSeconds:observed&&scan?seconds(scan.started_at,scan.completed_at):null,
    runnerSeconds:run.status==="completed"&&durations.every(v=>v!==null)?durations.reduce((a,b)=>a+b,0):null,
    runnerLabels:primary?.labels??[],lanePattern:[lane("Dev Rust"),lane("Dev Node")].join("/"),
    cache:"not classified",computeSeconds:null,billing:"not measured"};
}
const percentile=(items,p)=>items.length?[...items].sort((a,b)=>a-b)[Math.ceil(items.length*p)-1]:null;
const stats=items=>({samples:items.length,p50:percentile(items,.5),p95:percentile(items,.95),min:items.length?Math.min(...items):null,max:items.length?Math.max(...items):null});
export function summarize(sonar,gate) {
  const matched=new Map(gate.filter(s=>s.observed&&s.event==="pull_request"&&s.pr!==null).map(s=>[[s.pr,s.sourceSha,s.headBranch,s.target].join("|"),s]));
  const outcomes=new Map();
  let ignoredMetadataOnly=0;
  for(const s of sonar.filter(s=>s.cohort==="after").sort(chronological)){
    const identity=s.event==="pull_request"&&s.pr!==null?"pr|"+s.pr:
      ["push","workflow_dispatch"].includes(s.event)&&["dev","prerelease"].includes(s.target)?"branch|"+s.sourceSha:null;
    if(!identity)continue;
    const previous=outcomes.get(identity);
    // A title/body edit is not a new source result. A different SHA/target,
    // an unverified historical base, or any other skip still supersedes.
    if(s.metadataSkipEvidence==="confirmed"&&previous?.sourceIdentityVerified===true&&samePRSource(s,previous)){
      ignoredMetadataOnly++;
      continue;
    }
    outcomes.set(identity,s);
  }
  const terminal=[...outcomes.values()].filter(s=>s.status==="completed"&&s.conclusion!=="cancelled"&&s.primary!==null&&s.primary!=="skipped");
  const failures=terminal.filter(s=>!s.observed).length;
  const scans=[...outcomes.values()].filter(s=>s.observed);
  const uniquePR=new Map();
  for(const s of scans.filter(s=>s.event==="pull_request"&&s.pr!==null).sort((a,b)=>a.createdAt.localeCompare(b.createdAt)))uniquePR.set(s.pr,s);
  const branches=new Map();
  for(const s of scans.filter(s=>["push","workflow_dispatch"].includes(s.event)&&["dev","prerelease"].includes(s.target)))branches.set(s.sourceSha,s);
  const pairs=[...uniquePR.values()].map(s=>({sonar:s,gate:matched.get([s.pr,s.sourceSha,s.headBranch,s.target].join("|"))??null}));
  const groups={};
  const gateByPR=new Map();
  for(const s of gate.filter(s=>s.observed&&s.event==="pull_request"&&s.wallSeconds!==null&&s.pr!==null).sort((a,b)=>a.createdAt.localeCompare(b.createdAt)))gateByPR.set([s.cohort,s.target,s.pr].join("|"),s);
  for(const s of gateByPR.values()){
    const k=s.cohort+"|"+s.target+"|"+s.lanePattern+"|"+s.runnerLabels.join(",");
    (groups[k]??=[]).push(s.wallSeconds);
  }
  return {scannerOutcomes:{terminal:terminal.length,failures,failureRate:terminal.length?failures/terminal.length:null,excluded:outcomes.size-terminal.length},ignoredMetadataOnly,uniquePRScans:uniquePR.size,uniqueBranchCommits:branches.size,matchedSuccessfulGates:pairs.filter(p=>p.gate).length,
    scans:stats([...uniquePR.values(),...branches.values()].map(s=>s.jobSeconds).filter(Number.isFinite)),
    scanWall:stats([...uniquePR.values(),...branches.values()].map(s=>s.wallSeconds).filter(Number.isFinite)),
    gateCohorts:Object.fromEntries(Object.entries(groups).map(([k,v])=>[k,stats(v)])),
    pairs:pairs.map(p=>({pr:p.sonar.pr,sha:p.sonar.sourceSha,scan:p.sonar.id,gate:p.gate?.id??null})),
    minimumSampleCountMet:uniquePR.size>=10&&branches.size>=3,
    comparableP95Established:false,
    notes:"Distinct successful scanner submissions only, not confirmed server compute or PR decoration. Different cache/runner/change conditions are not automatically comparable. Runner seconds are occupied-job proxy, not billed minutes. First-job start delay is a scheduling proxy, primary start delay includes prerequisite jobs, primary-job created-to-started is a job-level scheduling proxy, and true runner queue time is unmeasured. Verified metadata-only edits do not replace a same-source historical result; unverified skips remain excluded. Validate compute, decoration, costs, and cohort conditions separately."};
}
function apiText(path) {
  return execFileSync(process.platform==="win32"?"C:/Program Files/GitHub CLI/gh.exe":"/usr/bin/gh",["api",path],{encoding:"utf8",timeout:30_000,maxBuffer:20*1024*1024,stdio:["ignore","pipe","pipe"]});
}
function api(path) { return JSON.parse(apiText(path)); }
export function collect(since,load=api,loadLog=load===api?apiText:()=>null) {
  const base="repos/"+REPOSITORY+"/actions";
  function collectKind(workflow,kind) {
    const response=load(base+"/workflows/"+workflow+"/runs?per_page=100&created="+encodeURIComponent(">="+since));
    // Do not quietly undercount in a busy repository.
    if(response.total_count>response.workflow_runs.length)throw new Error("more than 100 runs: shorten the observation window or collect explicitly paginated runs");
    const identified=response.workflow_runs.filter(source).map(run=>{
      if(run.event!=="pull_request"||run.pull_requests?.length)return run;
      // Closed PRs may be omitted by the Actions API. Recover only an exact head match.
      const prs=load("repos/"+REPOSITORY+"/commits/"+run.head_sha+"/pulls?per_page=100");
      const matches=prs.filter(p=>p.head?.sha===run.head_sha&&p.head.ref===run.head_branch&&p.head.repo?.full_name===REPOSITORY&&["dev","prerelease"].includes(p.base?.ref));
      return matches.length===1?{...run,pull_requests:[{number:matches[0].number,base:{ref:matches[0].base.ref}}]}:run;
    });
    if(kind!=="sonar")return latestRuns(identified).map(run=>{
      if(run.status!=="completed")return sampleRun(run,[],kind);
      const jobs=load(base+"/runs/"+run.id+"/attempts/"+run.run_attempt+"/jobs?per_page=100");
      if(jobs.total_count!==jobs.jobs.length)throw new Error("incomplete exact-attempt jobs");
      return sampleRun(run,jobs.jobs,kind);
    });
    const rows=latestAttempts(identified).map(run=>{
      let jobs=[];
      if(run.status==="completed"){
        const result=load(base+"/runs/"+run.id+"/attempts/"+run.run_attempt+"/jobs?per_page=100");
        if(result.total_count!==result.jobs.length)throw new Error("incomplete exact-attempt jobs");
        jobs=result.jobs;
      }
      const sample={...sampleRun(run,jobs,kind),metadataSkipEvidence:metadataSkip(run,jobs,loadLog),
        sourceIdentityVerified:false};
      return {sample,scanJob:job(jobs,"Sonar Scan (advisory)")};
    });
    // A PR association can reflect its current base, not its historical target.
    // For a source result that a metadata edit might retain,
    // confirm the original scan's SHA, PR and target in its exact job log.
    for(const {sample,scanJob} of rows){
      if(sample.sourceIdentityVerified||sample.pr===null||sample.event!=="pull_request"||
         !rows.some(({sample:later})=>later.metadataSkipEvidence==="confirmed"&&
           chronological(later,sample)>0&&samePRSource(sample,later)))continue;
      const log=readJobLog(scanJob,loadLog);
      sample.sourceIdentityVerified=typeof log==="string"&&logHasEnv(log,{
        SOURCE_SHA:sample.sourceSha,BASE_REF:sample.target,PR_NUMBER:String(sample.pr)});
    }
    return rows.map(({sample})=>sample);
  }
  const sonar=collectKind("sonar-quality.yml","sonar"),gate=collectKind("dev-pr-checks.yml","gate");
  return {schemaVersion:2,generatedAt:new Date().toISOString(),since,activation,sonar,gate,summary:summarize(sonar,gate)};
}
if(process.argv[1]&&import.meta.url===pathToFileURL(resolve(process.argv[1])).href){
  try{
    const [since,output]=process.argv.slice(2);
    if(!/^\d{4}-\d{2}-\d{2}$/.test(since??"")||!output)throw new Error("usage: node scripts/sonar-observation.mjs YYYY-MM-DD output.json");
    const evidence=collect(since);
    writeFileSync(output,JSON.stringify(evidence,null,2)+"\n");
    console.log(JSON.stringify(evidence.summary,null,2));
  }catch(error){console.error(error.message);process.exitCode=1;}
}
