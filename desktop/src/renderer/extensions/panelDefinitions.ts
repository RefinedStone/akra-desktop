import { COMMANDS } from "../../shared/commands";
import { t } from "../../shared/i18n";
import { typedFilter } from "../design/typedFilter";

/** 화면 ID의 유일한 정의. manifest는 실행 코드 경로를 지정하지 않는다. */
export const corePanels = [
  // plan 51: 열린 ChatGPT 대화의 목표이다. 다른 화면에는 탭이 없다.
  { id: "goal", label: t("extensions.tabGoal"), icon: "stack", testId: "goal-toggle" },
  { id: "review", label: t("extensions.tabChanges"), icon: "diff", testId: "review-toggle" },
  { id: "graph", label: t("extensions.tabGraph"), icon: "branch", testId: "git-graph-toggle" },
  { id: "kernel", label: "Akra", icon: "bolt", testId: "kernel-toggle" },
  { id: "issues", label: t("extensions.tabIssues"), icon: "eye", testId: "issues-toggle" },
  { id: "browser", label: t("extensions.tabBrowser"), icon: "globe", testId: "browser-toggle" },
  { id: "tunnel", label: "Tunnel", icon: "panel", testId: "tunnel-toggle" },
  { id: "delegation", label: t("extensions.tabDelegation"), icon: "message", testId: "delegation-toggle" },
  // plan 45: 열린 대화의 dot 일이다. dot 이 없는 사람에게는 탭이 없다.
  { id: "dot-jobs", label: t("extensions.tabDotJobs"), icon: "message", testId: "dot-jobs-toggle" },
  { id: "work", label: t("extensions.tabWork"), icon: "briefcase", testId: "work-toggle" },
  { id: "docs", label: t("extensions.tabDocuments"), icon: "book", testId: "documents-toggle" },
] as const satisfies readonly { id: string; label: string; icon: string; testId: string }[];

export const extensionPanels = [
  { id: "akra.tech-blog", version: 3, scope: "repository", label: t("extensions.blog"), words: t("extensions.blogWords"), icon: "book", testId: "tech-blog-toggle" },
  { id: "akra.storage-analysis", version: 1, scope: "local_user", label: t("extensions.tabStorage"), words: t("extensions.storageWords"), icon: "folder", testId: "storage-toggle" },
] as const satisfies readonly { id: string; version: number; scope: string; label: string; words: string; icon: string; testId: string }[];

export const lazyCorePanels = [
  { id: "skills", label: t("extensions.tabSkills"), icon: "stack", testId: "skills-toggle" },
  { id: "saved-views", label: t("extensions.groupView"), icon: "grid", testId: "saved-views-toggle" },
] as const satisfies readonly { id: string; label: string; icon: string; testId: string }[];

export const allPanels = [...corePanels, ...extensionPanels, ...lazyCorePanels] as const;
export type Panel = typeof allPanels[number];
export type PanelId = Panel["id"];
/** 도구 메뉴와 패널 탭이 같이 쓰는 묶음과 순서이다 (plan 48). */
export const panelGroups: readonly { readonly name: string; readonly ids: readonly PanelId[] }[] = [
  { name: t("extensions.groupRepository"), ids: ["review", "graph", "docs", "akra.tech-blog"] },
  { name: t("extensions.groupTodo"), ids: ["goal", "kernel", "issues", "work", "delegation", "dot-jobs", "saved-views"] },
  { name: t("common.tools"), ids: ["browser", "tunnel", "skills", "akra.storage-analysis"] },
];
export const panels: readonly Panel[] = panelGroups.flatMap(({ ids }) => ids.map(id => allPanels.find(panel => panel.id === id)!));
export type ExtensionPanelId = typeof extensionPanels[number]["id"];
export type RegisteredPanelId = ExtensionPanelId | typeof lazyCorePanels[number]["id"];
export const panelForExtension = (id: string | null) => extensionPanels.find(panel => panel.id === id);
/** 패널을 찾는 글이다: 이름과 다른 말. 명령이 있는 패널은 그 명령의 다른 말을 쓴다. */
export const panelText = (panel: Panel): string =>
  [panel.label, "words" in panel ? panel.words : COMMANDS.find(({ id }) => id === panel.id)?.words].filter(Boolean).join("\n");
/** 이름에 맞는 패널이 있으면 그것만이다. 다른 말까지 섞으면 "View" 의 Enter 가 "review" 를 가진 업무 패널을 연다. */
export function findPanels(shown: readonly Panel[], query: string): readonly Panel[] {
  const needle = query.trim().toLowerCase(), named = shown.filter(({ label }) => label.toLowerCase().includes(needle));
  return named.length > 0 ? named : typedFilter(shown, query, (panel) => panelText(panel).toLowerCase().includes(needle), panelText);
}
export const registeredPanel = (id: string | null) => [...extensionPanels, ...lazyCorePanels].find(panel => panel.id === id);
/** 지금 쓸 수 있는 패널이다. 도구 메뉴, 패널 탭, 팔레트가 같이 쓴다. */
export const availablePanels = (on: { goal: boolean; delegation: boolean; dotJobs: boolean; extensions: readonly string[] }): readonly Panel[] =>
  panels.filter(({ id }) => (id !== "goal" || on.goal) && (id !== "delegation" || on.delegation) && (id !== "dot-jobs" || on.dotJobs)
    && (!panelForExtension(id) || on.extensions.includes(id)));
export const isPanelId = (id: unknown): id is PanelId => typeof id === "string" && panels.some(panel => panel.id === id);
