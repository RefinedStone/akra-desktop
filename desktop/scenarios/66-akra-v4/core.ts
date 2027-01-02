// 계획 65 V4. 시나리오의 예시 값이다. 실제 장부나 저장소를 읽지 않는다.
// 화면은 무엇이 실패인지, 언제 사용자에게 묻는지 결정하지 않는다.
export const stages = [
  "decision", "sent", "review", "merged", "restored", "failed", "later",
  "progress", "stale", "same", "unknown", "replaced", "locked",
] as const;
export type Stage = typeof stages[number];

type Tone = "normal" | "warning" | "good" | "quiet";
export interface Event {
  at: string;
  what: string;
  tone: Tone;
}
interface Choice {
  label: string;
  next: Stage;
}
export interface Snapshot {
  tag: string;
  tone: Tone;
  title: string;
  summary: string;
  evidence: string;
  events: readonly Event[];
  decision?: { question: string; choices: readonly Choice[] };
  follow?: Choice;
  comparison?: readonly [string, string];
  progress?: boolean;
  approved?: boolean;
  restricted?: boolean;
}
const baseline: Event = { at: "어제", what: "새 대화의 첫 요청에 선택한 모델을 사용함", tone: "good" };
const change: Event = { at: "10:12", what: "설정을 읽는 코드가 변경됨", tone: "normal" };
const regression: Event = { at: "10:14", what: "새 대화에서 모델이 바뀌는 현상을 두 번 확인함", tone: "warning" };
const sent: Event = { at: "10:16", what: "리사2에 수정 요청을 보냄", tone: "normal" };
const reviewed: Event = { at: "10:26", what: "수정 PR을 독립 검토자에게 맡김", tone: "normal" };
const merged: Event = { at: "10:32", what: "독립 검토와 필수 검사 통과 후 dev에 병합함", tone: "good" };
const broken = [baseline, change, regression];
const repairing = [...broken, sent, reviewed];
const afterMerge = [...repairing, merged];
const proof = "설정에서 모델을 직접 고른 뒤 새 대화를 열었습니다. 입력창에는 선택이 남았지만 첫 요청은 자동 선택으로 전송됐습니다.";
const comparison = ["직접 선택한 모델", "자동 선택"] as const;
const results: Event[] = [
  { at: "1월 2일", what: "첫 실행에서 세 프로젝트 중 두 건 완료", tone: "normal" },
  { at: "1월 2일", what: "복구 후 세 건 모두 개발 브랜치에 병합", tone: "good" },
  { at: "1월 2일", what: "사용자 직접 응답은 확인하지 못함", tone: "warning" },
];
const record = "계획 65 · V3 판정 기록. 운영자가 사용자 대신 한 가지 형식을 골랐습니다. 수동 병합 두 건이 포함돼 있습니다.";
const report = { label: "V3 판정 보기", next: "progress" } as const;

export const snapshots: Record<Stage, Snapshot> = {
  decision: {
    tag: "결정 필요", tone: "warning", title: "새 대화에서 모델 선택이 풀립니다",
    summary: "기존 대화는 그대로입니다. 새 대화의 첫 요청만 자동 선택으로 바뀝니다.",
    decision: { question: "선택한 모델을 유지하도록 고칠까요?", choices: [
      { label: "이번만 수정하고 검증 후 dev에 병합", next: "sent" },
      { label: "보류", next: "later" },
    ] },
    comparison, evidence: proof, events: broken,
  },
  sent: {
    tag: "수신 확인 중", tone: "normal", title: "리사2에 수정을 요청했습니다",
    summary: "아직 작업을 시작했는지는 확인되지 않았습니다. 같은 요청을 다시 보내지 않습니다.",
    approved: true, events: [...broken, sent], evidence: "전송 기록이 있습니다. 작업 브랜치와 수정 PR은 아직 확인되지 않았습니다.",
    follow: { label: "수정 PR 도착", next: "review" },
  },
  review: {
    tag: "독립 검토 중", tone: "normal", title: "수정한 내용을 따로 검토하고 있습니다",
    summary: "리사2가 수정 PR을 올렸습니다. 다른 검토자가 같은 변경을 확인한 뒤 필수 검사 결과도 확인합니다.",
    approved: true, events: repairing, evidence: "수정 PR의 최신 커밋을 확인했습니다. 변경이 추가되면 이전 검토 결과를 사용하지 않습니다.",
    follow: { label: "검토와 검사 통과", next: "merged" },
  },
  merged: {
    tag: "다시 확인 중", tone: "normal", title: "병합 후 같은 검사를 다시 합니다",
    summary: "dev에 병합했습니다. 새 대화의 첫 요청이 선택한 모델을 쓰는지 확인하고 있습니다.",
    approved: true, events: afterMerge, evidence: "병합 전 PR 검사는 통과했습니다. 병합한 버전의 동작은 아직 확인되지 않았습니다.",
    follow: { label: "재검사 통과", next: "restored" },
  },
  restored: {
    tag: "dev에서 복구 확인", tone: "good", title: "새 대화에서도 선택한 모델을 씁니다",
    summary: "dev에서 첫 요청까지 확인했습니다. 현재 실행 중인 앱에 반영됐는지는 확인하지 못했습니다.",
    approved: true, comparison: ["직접 선택한 모델", "직접 선택한 모델"],
    events: [...afterMerge, { at: "10:35", what: "새 대화의 첫 요청까지 재검사 통과", tone: "good" }],
    evidence: "dev에서 다시 확인했습니다. 지금 실행 중인 앱에 이 변경이 들어 있는지는 확인하지 않았습니다.", follow: report,
  },
  failed: {
    tag: "복구 미확인", tone: "warning", title: "병합 후에도 문제가 남아 있습니다",
    summary: "한 번 허용한 수정을 마쳤습니다. 같은 작업을 반복하지 않고 멈췄습니다.",
    approved: true, comparison, events: [...afterMerge, { at: "10:35", what: "첫 요청이 여전히 자동 선택으로 전송됨", tone: "warning" }],
    evidence: "병합 후 원래 검사에 실패했습니다. 다시 맡기려면 범위와 남은 예산을 새로 확인해야 합니다.", follow: report,
  },
  later: {
    tag: "보류", tone: "quiet", title: "수정하지 않고 기록만 남겼습니다",
    summary: "같은 문제로 다시 묻지 않습니다. 다시 결정할 때는 최신 상태부터 확인합니다.",
    events: [...broken, { at: "10:16", what: "사용자가 수정을 보류함", tone: "quiet" }], evidence: "요청을 보내지 않았습니다. 새 PR도 없습니다.", follow: report,
  },
  progress: {
    tag: "일부 미검증", tone: "warning", title: "세 프로젝트의 변경을 모두 병합했습니다",
    summary: "두 건은 처음에, 남은 한 건은 복구 후 병합했습니다. 사용자가 직접 답하는 과정은 검증하지 못했습니다.",
    progress: true, events: results, evidence: record, follow: { label: "기록이 오래된 경우", next: "stale" },
  },
  stale: {
    tag: "지난 기록", tone: "quiet", title: "1월 2일 기준으로 세 건을 마쳤습니다",
    summary: "그 뒤의 변경은 읽지 못했습니다. 당시 사용자 직접 응답은 확인하지 못했습니다.",
    progress: true, events: results, evidence: record, follow: { label: "기능에 문제가 생긴 경우", next: "decision" },
  },
  same: {
    tag: "정상", tone: "good", title: "선택한 모델이 그대로 유지됩니다",
    summary: "파일 이름이 바뀌었지만 동작은 같습니다. 따로 결정할 일은 없습니다.",
    events: [baseline, { at: "10:12", what: "설정 파일 이름이 바뀜", tone: "normal" }, { at: "10:14", what: "첫 요청 검사 통과", tone: "good" }],
    evidence: "파일 위치를 갱신했습니다. 새 대화에서 선택한 모델을 사용했습니다.", follow: report,
  },
  unknown: {
    tag: "확인 보류", tone: "quiet", title: "지금은 동작을 확인할 수 없습니다",
    summary: "어제는 정상이었습니다. 최신 버전을 읽지 못해 수정은 시작하지 않았습니다.",
    events: [baseline, change, { at: "10:14", what: "개발 브랜치 조회 실패", tone: "quiet" }],
    evidence: "검사를 실행하지 못했습니다. 조회 실패로 기능이 깨졌다고 판단하지 않습니다.", follow: report,
  },
  replaced: {
    tag: "기준 변경", tone: "normal", title: "새 대화는 자동 선택으로 정했습니다",
    summary: "나중에 정한 기준을 따릅니다. 이전 선택을 되살리지 않습니다.",
    events: [baseline, { at: "10:12", what: "사용자가 새 대화의 기준을 자동 선택으로 바꿈", tone: "normal" }],
    evidence: "이전 기준의 검사를 중단했습니다. 새 기준이 실제로 적용됐는지는 확인 전입니다.", follow: report,
  },
  locked: {
    tag: "잠김", tone: "quiet", title: "확인을 중단했습니다",
    summary: "접근할 수 있는 기록만 표시합니다.", restricted: true, events: [], evidence: "",
  },
};

export function stageName(name: string): Stage {
  return stages.find((s) => s === name) ?? "decision";
}
