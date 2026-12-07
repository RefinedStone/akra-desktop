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
