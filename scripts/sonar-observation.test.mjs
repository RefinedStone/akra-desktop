import test from "node:test";
import assert from "node:assert/strict";
import {latestRuns,summarize,collect} from "./sonar-observation.mjs";
import {REPOSITORY} from "./sonar-report.mjs";
const sha="a".repeat(40);
const run={id:1,run_attempt:1,event:"pull_request",head_branch:"feature",head_sha:sha,head_repository:{full_name:REPOSITORY},repository:{full_name:REPOSITORY},pull_requests:[{number:1,base:{ref:"dev"}}],created_at:"2026-12-02T04:35:00Z",status:"completed",conclusion:"success"};
test("retries and reruns do not inflate observations",()=>{
  const newer={...run,run_attempt:2};
  assert.deepEqual(latestRuns([run,newer,{...run,id:2,head_repository:{full_name:"fork/repo"}}]),[newer]);
});
test("count unique PRs, distinct branch commits, exact head gate match and missing samples",()=>{
  const sample={id:1,pr:1,event:"pull_request",target:"dev",headBranch:"feature",sourceSha:sha,cohort:"after",observed:true,jobSeconds:30,wallSeconds:40,createdAt:"2026-12-02T04:40:00Z",lanePattern:"success/success",runnerLabels:["ubuntu-latest"]};
  const retry={...sample,id:2,createdAt:"2026-12-02T04:45:00Z"};
  const branch={...sample,id:3,event:"push",pr:null,headBranch:"dev"};
  const s=summarize([sample,retry,branch,{...branch,id:4,event:"workflow_dispatch"},{...sample,pr:2,observed:false}], [{...sample,id:8},{...sample,id:9,sourceSha:"b".repeat(40)}]);
  assert.equal(s.uniquePRScans,1);assert.equal(s.uniqueBranchCommits,1);assert.equal(s.matchedSuccessfulGates,1);assert.equal(s.pairs[0].gate,8);assert.equal(s.minimumSampleCountMet,false);assert.equal(s.comparableP95Established,false);
});
test("reject paginated truncated cohorts, exclude skipped/no-submission successes",()=>{
  assert.throws(()=>collect("2026-12-02",()=>({total_count:101,workflow_runs:[]})),/100/);
  const load=path=>path.includes("/jobs?")?{total_count:1,jobs:[{name:"Sonar Scan (advisory)",status:"completed",conclusion:"success",steps:[{name:"Submit Sonar analysis",conclusion:"skipped"}]}]}:{total_count:1,workflow_runs:[run]};
  assert.equal(collect("2026-12-02",load).summary.uniquePRScans,0);
});

test("rerun wall and queue timing are excluded; execution time remains measured",()=>{
  const rerun={...run,run_attempt:2};
  const jobs=[{name:"Sonar Scan (advisory)",status:"completed",conclusion:"success",started_at:"2026-12-03T04:35:00Z",completed_at:"2026-12-03T04:36:00Z",steps:[{name:"Submit Sonar analysis",conclusion:"success",started_at:"2026-12-03T04:35:10Z",completed_at:"2026-12-03T04:35:50Z"}]}];
  const evidence=collect("2026-12-02",path=>path.includes("/jobs?")?{total_count:1,jobs}:{total_count:1,workflow_runs:[rerun]});
  assert.equal(evidence.sonar[0].wallSeconds,null);
  assert.equal(evidence.sonar[0].queueSeconds,null);
  assert.equal(evidence.sonar[0].firstJobStartDelaySeconds,null);
  assert.equal(evidence.sonar[0].primaryStartDelaySeconds,null);
  assert.equal(evidence.sonar[0].primaryJobCreatedToStartedSeconds,null);
  assert.equal(evidence.sonar[0].jobSeconds,60);
  assert.equal(evidence.sonar[0].submissionSeconds,40);
});
test("newer failure supersedes successful PR and branch SHA is globally distinct",()=>{
  const sample={id:1,pr:1,event:"pull_request",target:"dev",headBranch:"feature",sourceSha:sha,cohort:"after",observed:true,status:"completed",conclusion:"success",primary:"success",jobSeconds:30,wallSeconds:40,createdAt:"2026-12-02T04:40:00Z"};
  const failed={...sample,id:2,sourceSha:"b".repeat(40),observed:false,primary:"failure",conclusion:"failure",createdAt:"2026-12-02T04:41:00Z"};
  const branch={...sample,id:3,event:"push",pr:null,headBranch:"dev"};
  const s=summarize([sample,failed,branch,{...branch,id:4,headBranch:"prerelease",target:"prerelease"}],[]);
  assert.equal(s.uniquePRScans,0);
  assert.equal(s.uniqueBranchCommits,1);
  assert.deepEqual(s.scannerOutcomes,{terminal:2,failures:1,failureRate:0.5,excluded:0});
});

test("dependent Dev Gate start delay is not runner queue time",()=>{
  const created="2026-12-03T12:07:27Z";
  const gateRun={...run,created_at:created};
  const jobs=[
    {name:"Dev Plan",status:"completed",conclusion:"success",started_at:"2026-12-03T12:07:30Z",completed_at:"2026-12-03T12:07:58Z"},
    {name:"Dev Rust",status:"completed",conclusion:"success",started_at:"2026-12-03T12:08:01Z",completed_at:"2026-12-03T12:12:31Z"},
    {name:"Dev Node",status:"completed",conclusion:"skipped",started_at:created,completed_at:created},
    {name:"Dev Gate",status:"completed",conclusion:"success",created_at:"2026-12-03T12:12:32Z",started_at:"2026-12-03T12:12:34Z",completed_at:"2026-12-03T12:12:55Z"},
  ];
  const evidence=collect("2026-12-03",path=>path.includes("/jobs?")?{total_count:jobs.length,jobs}:{total_count:1,workflow_runs:[gateRun]});
  assert.equal(evidence.schemaVersion,2);
  assert.equal(evidence.gate[0].queueSeconds,null);
  assert.equal(evidence.gate[0].firstJobStartDelaySeconds,3);
  assert.equal(evidence.gate[0].primaryStartDelaySeconds,307);
  assert.equal(evidence.gate[0].primaryJobCreatedToStartedSeconds,2);
  assert.equal(evidence.gate[0].wallSeconds,328);
  assert.equal(evidence.gate[0].jobSeconds,21);
});

const stamp="2026-12-07T07:46:51.7727891Z";
const envLog=env=>Object.entries(env).map(([k,v])=>stamp+"   "+k+": "+v).join("\n");
const eligibleMeta={METADATA_ONLY:"true",MODE:"multi",TARGET:"dev",PRIVATE:"false",FORK:"false",DRAFT:"false",BOT:"false"};
const sourceEnv={SOURCE_SHA:sha,BASE_REF:"dev",PR_NUMBER:"1"};
const scanJob={id:111,name:"Sonar Scan (advisory)",status:"completed",conclusion:"success",
  started_at:"2026-12-07T07:29:38Z",completed_at:"2026-12-07T07:31:36Z",
  steps:[{name:"Submit Sonar analysis",conclusion:"success",started_at:"2026-12-07T07:30:00Z",completed_at:"2026-12-07T07:31:20Z"}]};
const skipJobs=[{id:222,name:"Sonar eligibility (skipped)",status:"completed",conclusion:"success",
  steps:[{name:"Record eligibility skip",conclusion:"success"}]},
  {name:"Sonar Scan (advisory)",status:"completed",conclusion:"skipped",steps:[]}];
function metadataCohort({metaLog=envLog(eligibleMeta),sourceLog=envLog(sourceEnv),sourceConclusion="success",sourceSha=sha,metaSha=sha,sourceTarget="dev",metaTarget="dev",recover=false,extra=[]}={}){
  const old={...run,id:101,head_sha:sourceSha,created_at:"2026-12-07T07:29:31Z",
    conclusion:sourceConclusion,pull_requests:recover?[]:[{number:1,base:{ref:sourceTarget}}]};
  const meta={...run,id:102,head_sha:metaSha,created_at:"2026-12-07T07:46:47Z",
    pull_requests:recover?[]:[{number:1,base:{ref:metaTarget}}]};
  const rows=[meta,old,...extra.map(x=>x.run)];
  const jobRows=new Map([[101,[{...scanJob,conclusion:sourceConclusion}]],[102,skipJobs],
    ...extra.map(x=>[x.run.id,x.jobs])]);
  const load=p=>{
    if(p.includes("/workflows/sonar-quality.yml/"))return {total_count:rows.length,workflow_runs:rows};
    if(p.includes("/workflows/dev-pr-checks.yml/"))return {total_count:0,workflow_runs:[]};
    if(p.includes("/commits/"))return [{number:1,head:{sha:sourceSha,ref:"feature",repo:{full_name:REPOSITORY}},base:{ref:metaTarget}}];
    const id=Number(p.match(/\/runs\/(\d+)\/attempts/)[1]),jobs=jobRows.get(id);
    return {total_count:jobs.length,jobs};
  };
  return collect("2026-12-07",load,p=>p.endsWith("/222/logs")?metaLog:p.endsWith("/111/logs")?sourceLog:null);
}
test("verified metadata-only edit preserves exactly one source submission",()=>{
  const e=metadataCohort({recover:true});
  assert.equal(e.sonar.length,2);
  assert.equal(e.sonar.find(x=>x.id===101).sourceIdentityVerified,true);
  assert.equal(e.sonar.find(x=>x.id===102).metadataSkipEvidence,"confirmed");
  assert.equal(e.summary.uniquePRScans,1);
  assert.equal(e.summary.ignoredMetadataOnly,1);
  assert.equal(e.summary.pairs[0].scan,101);
});
test("missing, conflicting or ineligible skip evidence fails closed",()=>{
  for(const metaLog of [null,envLog({...eligibleMeta,DRAFT:"true"}),envLog({...eligibleMeta,MODE:"free"}),
    envLog({...eligibleMeta,METADATA_ONLY:"false"}),envLog(eligibleMeta)+"\n"+envLog({METADATA_ONLY:"false"})]){
    const e=metadataCohort({metaLog});
    assert.equal(e.summary.uniquePRScans,0);
    assert.equal(e.summary.ignoredMetadataOnly,0);
  }
});
test("metadata edit cannot retain an unproven source target or stale SHA",()=>{
  for(const opts of [{sourceLog:null},{sourceLog:envLog({...sourceEnv,BASE_REF:"prerelease"})},
    {sourceLog:envLog({...sourceEnv,PR_NUMBER:"999"})},{sourceLog:envLog({...sourceEnv,SOURCE_SHA:"b".repeat(40)})},
    {sourceSha:"b".repeat(40)},{sourceTarget:"prerelease"},{recover:true,sourceLog:envLog({...sourceEnv,BASE_REF:"prerelease"})}]){
    const e=metadataCohort(opts);
    assert.equal(e.summary.uniquePRScans,0);
    assert.equal(e.summary.ignoredMetadataOnly,0);
  }
});
test("verified metadata edit preserves failure, not earlier success",()=>{
  const e=metadataCohort({sourceConclusion:"failure"});
  assert.equal(e.summary.uniquePRScans,0);
  assert.deepEqual(e.summary.scannerOutcomes,{terminal:1,failures:1,failureRate:1,excluded:0});
  assert.equal(e.summary.ignoredMetadataOnly,1);
});
test("intervening source run on a different target cannot be revived by metadata edit",()=>{
  const next={...run,id:103,created_at:"2026-12-07T07:40:00Z",conclusion:"failure",pull_requests:[{number:1,base:{ref:"prerelease"}}]};
  const e=metadataCohort({extra:[{run:next,jobs:[{...scanJob,id:333,conclusion:"failure"}]}]});
  assert.equal(e.summary.uniquePRScans,0);
  assert.equal(e.summary.ignoredMetadataOnly,0);
});
test("a newer same-source failure still supersedes prior source and metadata outcomes",()=>{
  const next={...run,id:103,created_at:"2026-12-07T08:00:00Z",conclusion:"failure"};
  const e=metadataCohort({extra:[{run:next,jobs:[{...scanJob,id:333,conclusion:"failure"}]}]});
  assert.equal(e.summary.uniquePRScans,0);
  assert.deepEqual(e.summary.scannerOutcomes,{terminal:1,failures:1,failureRate:1,excluded:0});
});
