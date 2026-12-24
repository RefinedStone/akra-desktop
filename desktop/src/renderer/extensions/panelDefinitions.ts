
/** 화면 ID의 유일한 정의. manifest는 실행 코드 경로를 지정하지 않는다. */
export const corePanels = [
  // plan 51: 열린 ChatGPT 대화의 목표이다. 다른 화면에는 탭이 없다.
  { id: "goal", label: "목표", icon: "stack", testId: "goal-toggle" },
  { id: "review", label: "변경", icon: "diff", testId: "review-toggle" },
  { id: "graph", label: "그래프", icon: "branch", testId: "git-graph-toggle" },
  { id: "kernel", label: "Akra", icon: "bolt", testId: "kernel-toggle" },
  { id: "issues", label: "이슈", icon: "eye", testId: "issues-toggle" },
  { id: "browser", label: "브라우저", icon: "globe", testId: "browser-toggle" },
  { id: "tunnel", label: "Tunnel", icon: "panel", testId: "tunnel-toggle" },
  { id: "delegation", label: "위임", icon: "message", testId: "delegation-toggle" },
  // plan 45: 열린 대화의 dot 일이다. dot 이 없는 사람에게는 탭이 없다.
  { id: "dot-jobs", label: "dot 일", icon: "message", testId: "dot-jobs-toggle" },
  { id: "work", label: "업무", icon: "briefcase", testId: "work-toggle" },
  { id: "docs", label: "문서", icon: "book", testId: "documents-toggle" },
] as const satisfies readonly { id: string; label: string; icon: string; testId: string }[];

export const extensionPanels = [
  { id: "akra.tech-blog", version: 3, scope: "repository", label: "기술 블로그", icon: "book", testId: "tech-blog-toggle" },
  { id: "akra.storage-analysis", version: 1, scope: "local_user", label: "저장 공간", icon: "folder", testId: "storage-toggle" },
] as const satisfies readonly { id: string; version: number; scope: string; label: string; icon: string; testId: string }[];

export const lazyCorePanels = [
  { id: "skills", label: "스킬", icon: "stack", testId: "skills-toggle" },
  { id: "saved-views", label: "보기", icon: "grid", testId: "saved-views-toggle" },
] as const satisfies readonly { id: string; label: string; icon: string; testId: string }[];

export const allPanels = [...corePanels, ...extensionPanels, ...lazyCorePanels] as const;
export type Panel = typeof allPanels[number];
export type PanelId = Panel["id"];
/** 도구 메뉴와 패널 탭이 같이 쓰는 묶음과 순서이다 (plan 48). */
export const panelGroups: readonly { readonly name: string; readonly ids: readonly PanelId[] }[] = [
  { name: "이 저장소", ids: ["review", "graph", "docs", "akra.tech-blog"] },
  { name: "할 일", ids: ["goal", "kernel", "issues", "work", "delegation", "dot-jobs", "saved-views"] },
  { name: "도구", ids: ["browser", "tunnel", "skills", "akra.storage-analysis"] },
];
export const panels: readonly Panel[] = panelGroups.flatMap(({ ids }) => ids.map(id => allPanels.find(panel => panel.id === id)!));
export type ExtensionPanelId = typeof extensionPanels[number]["id"];
export type RegisteredPanelId = ExtensionPanelId | typeof lazyCorePanels[number]["id"];
export const panelForExtension = (id: string | null) => extensionPanels.find(panel => panel.id === id);
export const registeredPanel = (id: string | null) => [...extensionPanels, ...lazyCorePanels].find(panel => panel.id === id);
/** 지금 쓸 수 있는 패널이다. 도구 메뉴, 패널 탭, 팔레트가 같이 쓴다. */
export const availablePanels = (on: { goal: boolean; delegation: boolean; dotJobs: boolean; extensions: readonly string[] }): readonly Panel[] =>
  panels.filter(({ id }) => (id !== "goal" || on.goal) && (id !== "delegation" || on.delegation) && (id !== "dot-jobs" || on.dotJobs)
    && (!panelForExtension(id) || on.extensions.includes(id)));
export const isPanelId = (id: unknown): id is PanelId => typeof id === "string" && panels.some(panel => panel.id === id);
