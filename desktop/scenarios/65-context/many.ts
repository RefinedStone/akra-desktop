// V3 장면의 값이다. 같은 이름과 같은 물음을 id 로 구별하는지 본다.
export const MANY = ["running", "questions", "together", "unknown", "typing", "twelve"] as const;
export type ManyStage = typeof MANY[number];
export const isMany = (stage: string): stage is ManyStage => MANY.some((name) => name === stage);

export const TASKS = [
  { name: "키캡", goal: "결제한 주문을 환불할 수 있다", note: "발송 전에는 수수료가 없습니다.", progress: "기획 중" },
  { name: "말랭이 체험", goal: "지난 예약을 달력에서 다시 볼 수 있다", note: "예약은 한 번에 여덟 명까지 받습니다.", progress: "화면 확인 중" },
  { name: "별빛 서점", goal: "절판한 책을 검색에서 구별한다", note: "중고 도서도 검색합니다.", progress: "검색 고치는 중" },
  { name: "우리 동네에서 매주 토요일에만 여는 작은 도서관", goal: "예약한 책을 알린다", note: "토요일 오후 2시에 문을 엽니다.", progress: "자리를 기다림" },
  { name: "Sunrise Community Garden Booking Calendar", goal: "주말 일정을 고친다", note: "주말에는 두 팀이 함께 씁니다.", progress: "예산이 끝남" },
  { name: "메모", hint: "책상용", goal: "종이 크기를 고른다", note: "처음에는 A5입니다.", progress: "저장소를 쓸 수 없음" },
  { name: "메모", hint: "휴대용", goal: "지난 메모를 찾는다", note: "제목과 내용으로 찾습니다.", progress: "읽지 못함" },
  { name: "먼바다", goal: "아침에 물때를 알린다", note: "여섯 시에 알립니다.", progress: "기획 중" },
  { name: "연필꽂이", goal: "연필을 색으로 찾는다", note: "색 이름을 함께 적습니다.", progress: "끝남" },
  { name: "은하 우체국", goal: "답장을 예약한다", note: "편지함을 나눕니다.", progress: "자리를 기다림" },
  { name: "소리책", goal: "마지막에 읽은 쪽을 연다", note: "책마다 한 곳을 기억합니다.", progress: "그만둠" },
  { name: "낮달", goal: "달력을 인쇄한다", note: "일요일부터 한 주를 시작합니다.", progress: "인쇄 확인 중" },
] as const;
export const title = (index: number) => {
  const item = TASKS[index]!;
  return "hint" in item ? `${item.name} · ${item.hint}` : item.name;
};
export const TASK_QUESTIONS = [
  { id: "refund", tag: "키캡", text: "배송비도 돌려줄까요?", choices: ["함께 환불", "상품값만 환불"] },
  { id: "calendar", tag: "말랭이 체험", text: "지난 예약을 얼마나 보여 줄까요?", choices: ["한 달", "세 달"] },
];
export const PART_QUESTIONS = [
  { id: "part-1", tag: "프로젝트를 모름", text: "버튼을 키울 곳은 어디인가요?", choices: ["키캡", "말랭이 체험"] },
  { id: "part-2", tag: "프로젝트를 모름", text: "알림을 넣을 곳은 어디인가요?", choices: ["키캡", "말랭이 체험"] },
];
