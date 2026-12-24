// 앱 명령 표이다 (#2840). 팔레트, 단축키 창, renderer 의 단축키 처리, main 의 앱 메뉴가 이 표 하나를 읽는다.
// 명령 하나를 더하면 세 곳에 함께 나온다. 동작(무엇을 하는지)은 각 프로세스가 id 로 정한다.

export type CommandId =
  | "palette"
  | "new-thread"
  | "sidebar"
  | "right-panel"
  | "terminal"
  | "find"
  | "back"
  | "forward"
  | "fleet"
  | "next-attention"
  | "review"
  | "graph-actions"
  | "graph"
  | "kernel"
  | "issues"
  | "browser"
  | "tunnel"
  | "work"
  | "delegation"
  | "saved-views"
  | "docs"
  | "skills"
  | "theme"
  | "settings"
  | "new-window"
  | "zoom-in"
  | "zoom-out"
  | "zoom-reset";

export interface CommandSpec {
  id: CommandId;
  /** 단축키 창과 메뉴의 이름이다. */
  title: string;
  /** 팔레트의 이름이다. 없으면 `title` 이다. */
  paletteTitle?: string;
  /** 이름에 없지만 사람이 찾을 때 쓰는 낱말이다. 화면에는 보이지 않는다. */
  words?: string;
  /** 팔레트에 보일 때의 아이콘 이름이다. 없으면 팔레트에 없다. */
  paletteIcon?: string;
  /**
   * renderer 가 처리하는 `Cmd/Ctrl` + 글쇠이다. 값은 `KeyboardEvent.code` 이다 (한글 입력 상태에서도 같은 자리).
   * Shift·Alt 조합은 받지 않는다.
   */
  keys?: readonly string[];
  /** main 의 앱 메뉴가 처리하는 단축키이다 (Electron accelerator). */
  accelerator?: string;
  /** 단축키 창에 보일 글쇠 글이다. `Cmd/Ctrl` 표시는 앞에 붙인다. */
  keyLabel?: string;
}

export const COMMANDS: readonly CommandSpec[] = [
  { id: "palette", title: "검색과 명령", keys: ["KeyK"], keyLabel: "K" },
  { id: "new-thread", title: "새 스레드", paletteIcon: "pencil", keys: ["KeyN"], keyLabel: "N", words: "새 대화 new chat" },
  { id: "sidebar", title: "사이드바 열기 / 닫기", keys: ["KeyB"], keyLabel: "B" },
  { id: "right-panel", title: "오른쪽 패널 열기 / 닫기", keys: ["Backslash"], keyLabel: "\\" },
  { id: "terminal", title: "터미널 열기 / 닫기", paletteIcon: "terminal", keys: ["KeyJ", "Backquote"], keyLabel: "J", words: "셸 콘솔 shell console" },
  { id: "settings", title: "설정", paletteTitle: "설정 (글자 크기, 알림, 잠자기 방지)", paletteIcon: "sliders", accelerator: "CmdOrCtrl+,", keyLabel: ",", words: "환경설정 preferences 글꼴 font 알림 확장" },
  { id: "back", title: "뒤로 (마우스 뒤로 단추)", keys: ["BracketLeft"], keyLabel: "[" },
  { id: "forward", title: "앞으로 (마우스 앞으로 단추)", keys: ["BracketRight"], keyLabel: "]" },
  { id: "find", title: "대화 안 찾기 (⏎ 다음, ⇧⏎ 이전)", keys: ["KeyF"], keyLabel: "F" },
  { id: "zoom-in", title: "포커스한 영역 확대", accelerator: "CmdOrCtrl+Plus", keyLabel: "+" },
  { id: "zoom-out", title: "포커스한 영역 축소", accelerator: "CmdOrCtrl+-", keyLabel: "−" },
  { id: "zoom-reset", title: "포커스한 영역 실제 크기", accelerator: "CmdOrCtrl+0", keyLabel: "0" },
  { id: "new-window", title: "새 창", accelerator: "CmdOrCtrl+Shift+N", keyLabel: "⇧N" },
  { id: "next-attention", title: "다음 할 일", paletteIcon: "message", keys: ["KeyY"], keyLabel: "Y", words: "승인 질문 답변 대기" },
  { id: "fleet", title: "현황판 열기", paletteIcon: "grid", words: "할 일 dashboard board" },
  { id: "review", title: "변경 검토 패널", paletteIcon: "diff", keyLabel: "\\", words: "리뷰 diff git" },
  { id: "graph-actions", title: "선택한 커밋 작업", paletteIcon: "branch", keys: ["KeyG"], keyLabel: "G", words: "commit git" },
  { id: "graph", title: "커밋 그래프 패널", paletteIcon: "branch", words: "git 이력 history 브랜치 branch" },
  { id: "kernel", title: "Akra 커널 패널", paletteIcon: "bolt", words: "작업 task 병렬" },
  { id: "issues", title: "이슈 자동화 패널", paletteIcon: "eye", words: "issue 결정" },
  { id: "browser", title: "브라우저 패널", paletteIcon: "globe", words: "웹 web 미리보기 preview" },
  { id: "tunnel", title: "Tunnel 패널 (연결, 위임 켜기)", paletteIcon: "panel", words: "원격 remote" },
  { id: "work", title: "업무 패널 (GitHub, Jira, Notion)", paletteIcon: "briefcase", words: "linear projects pr 풀 리퀘스트 리뷰 요청 이슈 issue" },
  { id: "delegation", title: "위임 패널 (꺼져 있으면 Tunnel 을 연다)", paletteIcon: "message", words: "chatgpt" },
  { id: "saved-views", title: "저장한 보기 패널", paletteIcon: "grid", words: "필터 filter" },
  { id: "docs", title: "문서 패널", paletteIcon: "book", words: "markdown 계획 plan" },
  { id: "skills", title: "설치된 스킬 패널 (출처, 업데이트)", paletteIcon: "stack", words: "skill" },
  { id: "theme", title: "밝은 화면 / 어두운 화면", paletteIcon: "sun", words: "테마 다크 모드 dark light" },
];

/** 팔레트에 보이는 명령의 순서이다. 이전 팔레트와 같은 순서이다. */
export const PALETTE_ORDER: readonly CommandId[] = [
  "new-thread", "fleet", "next-attention", "review", "graph", "graph-actions", "docs", "kernel", "issues", "work", "delegation", "saved-views", "browser", "tunnel", "skills", "terminal", "theme", "settings",
];

/** 팔레트와 입력창의 / 명령이 같이 쓰는 찾기이다. `needle` 은 소문자이다. */
export function commandMatches(spec: CommandSpec, needle: string): boolean {
  return spec.id.startsWith(needle) || [spec.title, spec.paletteTitle, spec.words].some((text) => text?.toLowerCase().includes(needle));
}

export function command(id: CommandId): CommandSpec {
  const found = COMMANDS.find((spec) => spec.id === id);
  if (!found) throw new Error(`unknown command ${id}`);
  return found;
}

/** `Cmd/Ctrl` + 글쇠의 명령이다. 없으면 null 이다. */
export function commandForKey(code: string): CommandId | null {
  return COMMANDS.find((spec) => spec.keys?.includes(code))?.id ?? null;
}

/**
 * 단축키를 비교할 수 있는 글로 바꾼다. renderer 의 `KeyboardEvent.code` 와 메뉴의 accelerator 를 같은 모양으로 만든다.
 * 충돌 시험이 쓴다.
 */
export function shortcutIdentity(spec: CommandSpec): string[] {
  const fromCode = (code: string) =>
    code.startsWith("Key") ? code.slice(3) : ({ Backslash: "\\", Backquote: "`", BracketLeft: "[", BracketRight: "]", Comma: "," } as Record<string, string>)[code] ?? code;
  const keys = (spec.keys ?? []).map((code) => `Mod+${fromCode(code)}`);
  const menu = spec.accelerator ? [spec.accelerator.replace("CmdOrCtrl", "Mod")] : [];
  return [...keys, ...menu];
}
