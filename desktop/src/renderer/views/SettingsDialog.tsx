// 설정 화면이다 (plan 26 S1, plan 52). 앱 창을 모두 쓴다. 묶음이 한 번에 이어지고 왼쪽 목차가 지금 자리를 따라온다.
// 값은 main 이 저장하고 모든 창에 적용한다. 찾는 칸은 항목의 이름, 설명, 묶음 이름에서 찾는다.
import { isValidElement, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { locale, t } from "../../shared/i18n";
import { T } from "../design/T";
import type { AuxiliaryKindUsage, AuxiliaryUsageSnapshot, TokenObservation } from "../session/auxiliaryUsage";

import type { GatewayRestart } from "../../shared/bridge";
import { type AppSettings, DEFAULT_SETTINGS, type Editor, type FontArea, type KeepAwakeMode, MAX_FONT_PX, MIN_FONT_PX, type NotificationMode } from "../../shared/settings";
import { Icon, type IconName } from "../design/icons";
import { keepTabInside } from "../design/Overlay";
import type { RepositoryExtensions } from "../extensions/repositoryExtensions";
import { extensionPanels, panelForExtension } from "../extensions/registry";
import { CLAUDE_HOST } from "../session/desktopSession";
import { updateSettings, useSettings } from "../session/settingsStore";
import { matchesSetting } from "../session/settingsView";
import { CLAUDE_HINT } from "../sidebar/ClaudeOffer";
import { DOTS_CLOUD_HOST, MOD_KEY, openPanel, type SettingsGroupId, setRemoteHostWrites, setTheme, type ThemeChoice, useUiStore } from "../session/uiStore";
import { remoteHostKey, useDesktopStore } from "../session/desktopStore";
import { BODY_ZOOM_SCOPES, nextZoom, OTHER_ZOOM_SCOPES, panelZoomScope, SHELL_ZOOM_SCOPES, type ZoomScope } from "../../shared/zoom";
import { panels } from "../extensions/panelDefinitions";
import { useZoomFactor, zoomTargetLabel } from "./useZoom";
import { typedFilter } from "../design/typedFilter";
import { useEngineSettingsRows } from "./EngineSettingsRows";
import type { EngineSettingsController } from "./engineSettings";
import { useProjectContextRows } from "./ProjectContextRows";
import { Slot } from "../slots";
import { delegatedChatSettingsText, useDelegatedChatSettings } from "./useDelegatedChatSettings";

/** 설정의 묶음이다 (plan 52). 화면에 이 순서로 보인다. */
const SETTINGS_GROUPS: readonly { id: SettingsGroupId; name: string; icon: IconName }[] = [
  { id: "screen", name: t("views.settingsScreen"), icon: "sun" },
  { id: "chat", name: t("views.settingsAi"), icon: "message" },
  { id: "connect", name: t("views.settingsConnections"), icon: "globe" },
  { id: "notify", name: t("views.settingsAlerts"), icon: "clock" },
  { id: "extensions", name: t("common.extensions"), icon: "grid" },
];

/** 설정 항목 하나이다. `hint` 는 늘 보인다: 비용과 권한의 경고는 여기에 적는다. `detail` 은 "자세히" 를 누르면 보인다. */
export interface SettingRow {
  id: string;
  group: SettingsGroupId;
  label: string;
  hint: string;
  detail?: string;
  /** 화면의 글에 없지만 사람이 찾을 때 쓰는 낱말이다. */
  words?: string;
  control: ReactNode;
}

function Segmented<T extends string>({ value, options, onChange, testId }: { value: T; options: readonly (readonly [T, string])[]; onChange(value: T): void; testId: string }) {
  return (
    <div className="segmented" data-testid={testId}>
      {options.map(([option, label]) => (
        <button key={option} type="button" className={option === value ? "selected" : undefined} aria-pressed={option === value} onClick={() => onChange(option)} data-value={option}>
          {label}
        </button>
      ))}
    </div>
  );
}

function Stepper({ value, label, onStep, onReset, canDecrease, canIncrease, testId }: { value: string; label: string; onStep(delta: -1 | 1): void; onReset(): void; canDecrease: boolean; canIncrease: boolean; testId: string }) {
  return (
    <div className="stepper" data-testid={testId}>
      <button type="button" className="icon-button" title={t("views.decrease", { name: label })} onClick={() => onStep(-1)} disabled={!canDecrease}>
        <Icon name="minus" size={14} />
      </button>
      <button type="button" className="stepper-value" title={t("common.resetDefault")} onClick={onReset} data-testid={`${testId}-value`}>
        {value}
      </button>
      <button type="button" className="icon-button" title={t("views.increase", { name: label })} onClick={() => onStep(1)} disabled={!canIncrease}>
        <Icon name="plus" size={14} />
      </button>
    </div>
  );
}

const FONT_ROWS: readonly (readonly [FontArea, string, string])[] = [
  ["ui", t("views.fontUi"), t("views.fontUiHint")],
  ["reading", t("views.fontConversation"), t("views.fontConversationHint")],
  ["code", t("views.fontCode"), t("views.fontCodeHint")],
  ["terminal", t("views.fontTerminal"), t("views.fontTerminalHint")],
];

const NOTIFICATION_MODES: readonly (readonly [NotificationMode, string])[] = [
  ["off", t("common.turnOff")],
  ["background", t("views.alertBackground")],
  ["always", t("common.always")],
];

const KEEP_AWAKE_MODES: readonly (readonly [KeepAwakeMode, string])[] = [
  ["off", t("views.modeOff")],
  ["working", t("views.awakeWorking")],
  ["on", t("common.always")],
];

/** 설정 창에서 고를 수 있는 확대 영역이다. 사이드바와 위 막대는 여기서만 바꾼다. */
const ZOOM_TARGETS: readonly ZoomScope[] = [
  ...BODY_ZOOM_SCOPES, ...SHELL_ZOOM_SCOPES, ...panels.map((panel) => panelZoomScope(panel.id)), ...OTHER_ZOOM_SCOPES,
];

function ZoomControl() {
  const [scope, setScope] = useState<ZoomScope>("thread");
  const factor = useZoomFactor(scope);
  return (
    <div className="zoom-control">
      <select value={scope} onChange={(event) => setScope(event.target.value as ZoomScope)} aria-label={t("views.zoomArea")} data-testid="settings-zoom-scope">
        {ZOOM_TARGETS.map((target) => <option key={target} value={target}>{zoomTargetLabel(target)}</option>)}
      </select>
      <Stepper value={`${Math.round(factor * 100)}%`} label={t("views.zoomOf", { area: zoomTargetLabel(scope) })} onStep={(delta) => window.akra.zoom.step(scope, delta === 1 ? "in" : "out")} onReset={() => window.akra.zoom.step(scope, "reset")} canDecrease={nextZoom(factor, "out") !== factor} canIncrease={nextZoom(factor, "in") !== factor} testId="settings-zoom" />
    </div>
  );
}

/** 설정이나 Codex 를 바꾼 뒤 Gateway 를 새로 띄운다. */
function GatewayControl() {
  const [result, setResult] = useState<GatewayRestart | "asking" | null>(null);
  const [error, setError] = useState("");
  const working = result === "asking";
  const restart = async () => {
    setError("");
    setResult("asking");
    try {
      setResult(await window.akra.restartGateway());
    } catch (failure) {
      setResult(null);
      setError(failure instanceof Error ? failure.message : String(failure));
    }
  };
  return <div>
    <button type="button" disabled={working} onClick={() => void restart()} data-testid="settings-gateway-restart">{working ? t("views.gatewayRestarting") : t("views.gatewayRestart")}</button>
    {!working && result && <p className="muted" role="status">{t(result === "restarted" ? "views.gatewayRestarted" : result === "busy" ? "views.gatewayBusy" : "views.gatewayExternal")}</p>}
    {error && <p role="alert">{error}</p>}
  </div>;
}

function DelegatedChatControl() {
  const { state, changing, error, setEnabled } = useDelegatedChatSettings();
  const restricted = state?.reason === "restricted_environment";
  const retryConnection = state?.enabled && !state.active && state.reason === "start_failed";
  return <div>
    <label>
      <input type="checkbox" checked={state?.enabled ?? false}
        disabled={!state || (!state.enabled && (restricted || changing || state.reason === "stop_failed")) || state.reason === "stopping"}
        onChange={event => void setEnabled(event.target.checked)}
        aria-label={t("views.delegation")} data-testid="settings-delegated-chat" />
      {state?.enabled ? t("common.on") : t("common.off")}
    </label>
    <p className="muted" role="status" data-testid="settings-delegated-chat-status">{delegatedChatSettingsText(state)}</p>
    {state?.reason === "settings_save_failed" && <button type="button" disabled={changing}
      onClick={() => void setEnabled(false)}>{t("views.saveOffAgain")}</button>}
    {retryConnection && <button type="button" disabled={changing}
      onClick={() => void setEnabled(true)}>{t("views.reconnect")}</button>}
    {error && <p role="alert">{error}</p>}
  </div>;
}

function AuxiliaryStatus({ kind }: { kind: "title" | "nextPrompt" }) {
  const capability = useDesktopStore(state => state.gateway?.conversationAuxiliary);
  const label = capability?.[kind] !== true ? t("views.auxUnsupported")
    : capability.backend === "codex" ? t("views.auxCodex")
    : t("views.auxApi");
  return <span className="muted">{label}</span>;
}

function formatObservedTokens(tokens: TokenObservation, settled: number): string {
  if (tokens.knownTotal === null) return t("common.unknown");
  const partial = tokens.partialCalls ?? 0;
  const known = tokens.knownTotal.toLocaleString(locale());
  return partial > 0 ? t("views.tokensPartial", { known, calls: tokens.knownCalls, settled, partial }) : t("views.tokens", { known, calls: tokens.knownCalls, settled });
}

function AuxiliaryUsageLine({ label, usage }: { label: string; usage: AuxiliaryKindUsage }) {
  const settled = usage.settledProviderEntries;
  const outcomes = usage.outcomes;
  const count = (key: string) => outcomes[key] ?? 0;
  const failures = count("invalidOutput") + count("unavailable") + count("timeout")
    + count("incomplete") + count("refused") + count("providerError") + count("rateLimited");
  const skipped = count("ineligible") + count("unsupported") + count("busy")
    + count("alreadyAttempted") + count("budgetExhausted");
  const inFlight = usage.providerEntries - settled;
  const pending = usage.requests - Object.values(outcomes).reduce((sum, value) => sum + value, 0) - inFlight;
  return <div data-testid={`auxiliary-usage-${label}`}>
    <strong>{label}</strong>
    <div>{t("views.auxRequests", { requests: usage.requests, entries: usage.providerEntries, settled })}</div>
    <div>{t("views.auxOutcomes", { candidates: count("candidate"), none: count("noCandidate"), failures, cancelled: count("cancelled"), skipped })}</div>
    <div>{t("views.auxSkipped", { ineligible: count("ineligible"), unsupported: count("unsupported"), busy: count("busy"), repeated: count("alreadyAttempted"), budget: count("budgetExhausted") })}</div>
    <div>{t("views.auxFailed", { output: count("invalidOutput"), unavailable: count("unavailable"), timeout: count("timeout"), incomplete: count("incomplete"), refused: count("refused"), provider: count("providerError"), rate: count("rateLimited") })}</div>
    <div>{t("views.auxPending", { pending, running: inFlight })}</div>
    <div>{t("views.auxTokens", { input: formatObservedTokens(usage.inputTokens, settled), output: formatObservedTokens(usage.outputTokens, settled) })}</div>
    <div>{t("views.auxCached", { tokens: formatObservedTokens(usage.cachedTokens, settled) })}</div>
    <div>{t("views.auxLatency", { p50: usage.latencyMs.p50 ?? t("common.unknown"), p95: usage.latencyMs.p95 ?? t("common.unknown") })}</div>
  </div>;
}

function AuxiliaryUsageControl({ read }: { read?: (signal: AbortSignal) => Promise<AuxiliaryUsageSnapshot | null> }) {
  const connection = useDesktopStore(state => state.connection);
  const gateway = useDesktopStore(state => state.gateway);
  const supported = gateway?.conversationAuxiliary?.title || gateway?.conversationAuxiliary?.nextPrompt;
  const [usage, setUsage] = useState<AuxiliaryUsageSnapshot | null>(null);
  const [phase, setPhase] = useState<"idle" | "loading" | "ready" | "unavailable">("idle");
  const generation = useRef(0);
  const activeRead = useRef<AbortController | null>(null);
  useEffect(() => {
    generation.current++;
    setUsage(null); setPhase("idle");
    return () => {
      generation.current++;
      activeRead.current?.abort();
      activeRead.current = null;
    };
  }, [connection, gateway]);
  if (!read || !supported || connection?.phase !== "connected") return <span className="muted">{t("views.auxUnsupported")}</span>;
  const refresh = async () => {
    const ticket = ++generation.current;
    activeRead.current?.abort();
    const controller = new AbortController();
    activeRead.current = controller;
    setUsage(null); setPhase("loading");
    let result: AuxiliaryUsageSnapshot | null = null;
    try { result = await read(controller.signal); } catch { /* No result does not mean zero usage. */ }
    if (ticket !== generation.current || controller.signal.aborted) return;
    activeRead.current = null;
    setUsage(result); setPhase(result ? "ready" : "unavailable");
  };
  return <div data-testid="auxiliary-usage">
    <button type="button" disabled={phase === "loading"} onClick={() => void refresh()}>{t("views.auxRead")}</button>
    <div role="status" className="muted">{phase === "loading" ? t("views.auxReading") : phase === "unavailable" ? t("views.auxUnreadable") : phase === "ready" ? t("views.auxSince") : t("views.auxThisProcess")}</div>
    {usage && <><p className="muted">{t("views.auxCandidatesHint")}</p><AuxiliaryUsageLine label={t("common.title")} usage={usage.title}/><AuxiliaryUsageLine label={t("views.nextInput")} usage={usage.nextPrompt}/></>}
  </div>;
}

/** 이 PC 에서 찾은 편집기 가운데 하나를 고른다. 고른 것을 지웠으면 자동과 같다. */
function EditorControl({ choice }: { choice: string }) {
  const [found, setFound] = useState<readonly Editor[] | null>(null);
  useEffect(() => { void window.akra.settings.editors().then(setFound, () => setFound([])); }, []);
  if (!found) return <span className="muted">{t("common.loading")}</span>;
  return (
    <select aria-label={t("views.editor")} value={choice === "folder" || found.some(({ id }) => id === choice) ? choice : "auto"}
      onChange={(event) => updateSettings({ editor: event.target.value })} data-testid="settings-editor">
      <option value="auto">{found[0] ? t("views.editorAuto", { name: found[0].name }) : t("views.editorNone")}</option>
      {found.map(({ id, name }) => <option key={id} value={id}>{name}</option>)}
      <option value="folder">{t("views.editorFolder")}</option>
    </select>
  );
}

function settingsRows(settings: AppSettings, theme: ThemeChoice, readAuxiliaryUsage?: (signal: AbortSignal) => Promise<AuxiliaryUsageSnapshot | null>): SettingRow[] {
  const fontRows = FONT_ROWS.map<SettingRow>(([area, label, hint]) => {
    const size = settings.fonts[area];
    const setSize = (next: number) => updateSettings({ fonts: { [area]: next } });
    return {
      id: `font-${area}`,
      group: "screen",
      label,
      hint,
      words: t("views.fontWords"),
      control: <Stepper value={`${size}px`} label={label} onStep={(delta) => setSize(size + delta)} onReset={() => setSize(DEFAULT_SETTINGS.fonts[area])} canDecrease={size > MIN_FONT_PX} canIncrease={size < MAX_FONT_PX} testId={`settings-font-${area}`} />,
    };
  });
  return [
    {
      id: "theme",
      group: "screen",
      label: t("views.theme"),
      hint: t("views.themeHint"),
      words: t("commands.themeWords"),
      control: (
        <Segmented
          value={theme}
          options={[
            ["system", t("common.system")],
            ["light", t("views.themeLight")],
            ["dark", t("views.themeDark")],
          ]}
          onChange={setTheme}
          testId="settings-theme"
        />
      ),
    },
    {
      id: "zoom",
      group: "screen",
      label: t("views.zoom"),
      hint: t("views.zoomHint"),
      detail: t("views.zoomDetail", { key: MOD_KEY }),
      words: t("views.zoomWords"),
      control: <ZoomControl />,
    },
    ...fontRows,
    {
      id: "conversation-detail",
      group: "chat",
      label: t("views.detailLevel"),
      hint: t("views.detailLevelHint"),
      control: <Segmented value={settings.conversationDetail}
        options={[["normal", t("common.normal")], ["detailed", t("common.detailed")]]}
        onChange={conversationDetail => updateSettings({ conversationDetail })} testId="settings-conversation-detail" />,
    },
    {
      id: "send-key",
      group: "chat",
      label: t("views.sendKey"),
      hint: t(settings.sendKey === "enter" ? "views.sendKeyEnter" : "views.sendKeyMod", { key: MOD_KEY }),
      control: <Segmented value={settings.sendKey}
        options={[["enter", "Enter"], ["mod-enter", `${MOD_KEY}Enter`]]}
        onChange={sendKey => updateSettings({ sendKey })} testId="settings-send-key" />,
    },
    {
      id: "editor",
      group: "chat",
      label: t("views.editor"),
      hint: t("views.editorHint"),
      words: t("views.editorWords"),
      control: <EditorControl choice={settings.editor} />,
    },
    {
      id: "auto-title",
      group: "chat",
      label: t("views.aiTitles"),
      hint: t("views.aiTitlesHint"),
      detail: t("views.aiTitlesDetail"),
      control: <AuxiliaryStatus kind="title" />,
    },
    {
      id: "next-prompt",
      group: "chat",
      label: t("views.nextPrediction"),
      hint: t("views.nextPredictionHint"),
      detail: t("views.nextPredictionDetail"),
      words: t("views.nextPredictionWords"),
      control: <AuxiliaryStatus kind="nextPrompt" />,
    },
    {
      id: "auxiliary-usage",
      group: "chat",
      label: t("views.auxUsage"),
      hint: t("views.auxUsageHint"),
      detail: t("views.auxUsageDetail"),
      control: <AuxiliaryUsageControl read={readAuxiliaryUsage} />,
    },
    {
      id: "gateway",
      group: "connect",
      label: "Akra Gateway",
      hint: t("views.gatewayHint"),
      detail: t("views.gatewayDetail"),
      words: t("views.gatewayWords"),
      control: <GatewayControl />,
    },
    {
      id: "delegated-chat",
      group: "connect",
      label: t("views.delegation"),
      hint: t("views.delegationHint"),
      detail: t("views.delegationDetail"),
      control: <DelegatedChatControl />,
    },
    {
      id: "agent-ui",
      group: "chat",
      label: t("views.agentScreen"),
      hint: t("views.agentScreenHint"),
      detail: t("views.agentScreenDetail"),
      control: (
        <input type="checkbox" checked={settings.agentUi} onChange={(event) => updateSettings({ agentUi: event.target.checked })} aria-label={t("views.agentScreen")} data-testid="settings-agent-ui" />
      ),
    },
    {
      id: "notify-mode",
      group: "notify",
      label: t("views.osAlerts"),
      hint: t("views.osAlertsHint"),
      detail: t("views.osAlertsDetail"),
      words: t("views.osAlertsWords"),
      control: <Segmented value={settings.notifications.mode} options={NOTIFICATION_MODES} onChange={(mode) => updateSettings({ notifications: { mode } })} testId="settings-notify-mode" />,
    },
    {
      id: "notify-sound",
      group: "notify",
      label: t("views.alertSound"),
      hint: t("views.alertSoundHint"),
      control: (
        <input type="checkbox" checked={settings.notifications.sound} onChange={(event) => updateSettings({ notifications: { sound: event.target.checked } })} aria-label={t("views.alertSound")} data-testid="settings-notify-sound" />
      ),
    },
    {
      id: "keep-awake",
      group: "notify",
      label: t("views.keepAwake"),
      hint: t("views.keepAwakeHint"),
      words: t("views.keepAwakeWords"),
      control: <Segmented value={settings.keepAwake} options={KEEP_AWAKE_MODES} onChange={(keepAwake) => updateSettings({ keepAwake })} testId="settings-keep-awake" />,
    },
  ];
}

/** 명령 창이 이름으로 찾는 설정이다. 값은 보이지 않으므로 기본값으로 만든다. 호스트와 확장의 항목은 연결마다 다르므로 없다. */
export const findableSettings = (): readonly Omit<SettingRow, "control">[] => settingsRows(DEFAULT_SETTINGS, "system");

function ExtensionControl({ extensions, id, enabled, compatible, lifecycle }: { extensions: RepositoryExtensions; id: string; enabled: boolean; compatible: boolean; lifecycle: string }) {
  const [error, setError] = useState("");
  const panel = panelForExtension(id);
  // 정리하지 못한 확장은 커널이 켜지 않는다. 끄기를 다시 보내면 커널이 정리를 다시 한다.
  const failed = lifecycle === "error" && compatible;
  return <div>
    <div className="segmented">
      <button disabled={!extensions.ready || (!compatible && !enabled) || extensions.pending.includes(id) || lifecycle === "disabling"} aria-pressed={enabled} onClick={async () => {
        setError("");
        try { await extensions.configure(id, failed ? false : !enabled); } catch (failure) { setError(failure instanceof Error ? failure.message : String(failure)); }
      }}>{extensions.pending.includes(id) ? t("views.changing") : lifecycle === "disabling" ? t("views.turningOff") : failed ? t("views.cleanUpAgain") : enabled ? t("common.turnOff") : t("common.turnOn")}</button>
      {enabled && lifecycle === "enabled" && extensions.enabledIds.includes(id) && panel && <button onClick={() => openPanel(panel.id)}>{t("common.open")}</button>}
    </div>
    {error && <p role="alert">{error}</p>}
  </div>;
}

interface ChatSetup { label: string; connected: boolean; next(): void }

/** `full` 이면 전체 설명을 펼쳐 둔다. */
function SettingItem({ row, full }: { row: SettingRow; full: boolean }) {
  const [open, setOpen] = useState(false);
  // 켜고 끄는 칸 하나이면 글을 눌러도 된다. 칸이 여럿이면 글이 어느 것인지 알 수 없다.
  const Row = isValidElement(row.control) && row.control.type === "input" ? "label" : "div";
  return (
    <Row className="settings-row" data-testid={`settings-row-${row.id}`}>
      <div className="settings-text">
        <span>{row.label}</span>
        <span className="muted">
          {row.hint}
          {row.detail && !full && <> <button type="button" className="settings-more" aria-expanded={open} aria-label={`${row.label} ${open ? t("common.collapse") : t("common.details")}`} onClick={() => setOpen(!open)}>{open ? t("common.collapse") : t("common.details")}</button></>}
        </span>
        {row.detail && (full || open) && <span className="muted settings-detail">{row.detail}</span>}
      </div>
      {row.control}
    </Row>
  );
}

const focusSetup = (within: HTMLElement) => within.querySelector<HTMLElement>(":is(input, button, summary)")?.focus();

/** 왼쪽 목차와 모든 묶음이다. */
function SettingsList({ entries, chatSetup, remoteHosts, writeHosts }: { entries: readonly SettingRow[]; chatSetup?: ChatSetup | null; remoteHosts: string; writeHosts: readonly string[] }) {
  const start = useUiStore((state) => state.settingsGroup);
  const [query, setQuery] = useState("");
  // 대화를 시작하려고 연 설정은 필요한 항목만 보인다. 찾거나 묶음을 고르면 보통 설정이다.
  const [setup, setSetup] = useState(!!chatSetup);
  const [current, setCurrent] = useState<string>(start ?? "screen");
  const body = useRef<HTMLDivElement>(null);
  /** 목차로 옮긴 스크롤 위치이다. 끝의 묶음은 맨 위까지 못 올라오므로, 그 위치에서는 누른 묶음을 고른 것으로 둔다. */
  const jumpedTo = useRef<number | null>(null);
  const go = (id: string) => {
    const box = body.current!;
    box.querySelector(`[data-group="${id}"]`)?.scrollIntoView({ block: "start" });
    jumpedTo.current = box.scrollTop;
    setCurrent(id);
  };
  useEffect(() => { if (start && !chatSetup) go(start); }, []);
  const follow = () => {
    const box = body.current!;
    // 브라우저는 한 프레임의 스크롤을 이벤트 하나로 합친다. 그래서 이벤트 수가 아니라 위치로 구별한다.
    if (box.scrollTop === jumpedTo.current) return;
    jumpedTo.current = null;
    const shown = [...box.querySelectorAll<HTMLElement>("[data-group]")];
    const atEnd = box.scrollTop > 0 && box.scrollTop + box.clientHeight >= box.scrollHeight - 1;
    const line = box.getBoundingClientRect().top + 60;
    const now = atEnd ? shown.at(-1) : shown.filter((section) => section.getBoundingClientRect().top <= line).at(-1);
    if (now?.dataset.group) setCurrent(now.dataset.group);
  };
  const setupVisible = chatSetup && setup;
  const chatgptMissing = !remoteHosts.split(",").includes("chatgpt-poc");
  // Gateway 를 다시 시작하면 누른 단추가 없어지고 다음 단계가 나온다. 키보드가 그 자리에서 이어진다.
  useEffect(() => {
    if (setupVisible && !document.activeElement?.closest("dialog button, dialog input, dialog summary")) focusSetup(body.current!);
  }, [chatgptMissing]);
  const texts = (row: SettingRow) => [SETTINGS_GROUPS.find(({ id }) => id === row.group)!.name, row.label, row.hint, row.detail ?? "", row.words ?? ""];
  const rows = setupVisible ? entries.filter(row => row.id === (chatgptMissing ? "gateway" : "remote-write-chatgpt-poc"))
    : typedFilter(entries, query, row => matchesSetting(texts(row), query), row => texts(row).join(" "));
  return <div className="settings-page">
    <nav className="settings-nav" aria-label={t("views.settingsGroups")}>
      <div className="palette-input">
        <Icon name="search" />
        <input aria-label={t("views.findSettings")} value={query} placeholder={t("views.findSettings")} onChange={(event) => { setQuery(event.target.value); setSetup(false); }} data-testid="settings-search" />
      </div>
      {SETTINGS_GROUPS.map(({ id, name, icon }) => (
        <button key={id} type="button" aria-current={!query && !setupVisible && id === current ? "true" : undefined} disabled={!!query} onClick={() => { flushSync(() => setSetup(false)); go(id); }} data-testid={`settings-nav-${id}`}>
          <Icon name={icon} size={14} />{name}
        </button>
      ))}
    </nav>
    <div className="settings-body" ref={body} onScroll={follow}>
      {setupVisible && <section className="chat-setup">
        <h3>{chatSetup.label}</h3>
        {chatgptMissing ? <p role="status">
          {t("views.chatgptMissing")}
          <details><summary>{t("views.howToConnect")}</summary><T k="views.chatgptEnv" values={{ variable: <code>AKRA_CHATGPT_SHIM=1</code>, file: <code>~/.akra/chatgpt-shim/enabled</code>, home: <code>AKRA_HOME</code> }} /></details>
        </p> : !writeHosts.includes("chatgpt-poc")
          ? <p>{t("views.chatgptAllowWrites")}</p>
          : chatSetup.connected ? <button type="button" className="button primary" onClick={chatSetup.next}>{t("views.choosePlace")}</button>
          : <p role="status">{t("views.chatgptWaiting")}</p>}
      </section>}
      {SETTINGS_GROUPS.map(({ id, name }) => {
        const mine = rows.filter((row) => row.group === id);
        return mine.length > 0 && <section key={id} data-group={id}>
          <h3>{name}</h3>
          {mine.map((row) => <SettingItem key={row.id} row={row} full={!!setupVisible} />)}
        </section>;
      })}
      {rows.length === 0 && !setupVisible && <p className="empty-row">{t("views.noSettings")}</p>}
    </div>
  </div>;
}

/** 확장이 하는 일이다. 모델 사용량을 쓰면 적는다. */
const EXTENSION_HINTS: Partial<Record<string, string>> = {
  "akra.tech-blog": t("views.techBlogHint"),
  "akra.storage-analysis": t("views.storageHint"),
};

export function SettingsDialog({ extensions, localExtensions, chooseFolder, readAuxiliaryUsage, chatSetup, engineSettings }: {
  engineSettings?: EngineSettingsController;
  chatSetup?: ChatSetup | null;
  extensions?: RepositoryExtensions; localExtensions?: RepositoryExtensions; chooseFolder?: () => Promise<void>; readAuxiliaryUsage?: (signal: AbortSignal) => Promise<AuxiliaryUsageSnapshot | null> } = {}) {
  const settings = useSettings();
  const theme = useUiStore((state) => state.themeChoice);
  const barScale = useZoomFactor("topbar");
  const close = () => useUiStore.setState({ overlay: null });
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const node = dialog.current!;
    const trigger = document.activeElement;
    node.showModal();
    if (chatSetup) focusSetup(node.querySelector<HTMLElement>(".settings-body")!);
    else node.querySelector<HTMLInputElement>(".palette-input input")?.focus();
    return () => {
      node.close();
      if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus({ preventScroll: true });
    };
  }, []);
  const entries = [...settingsRows(settings, theme, readAuxiliaryUsage), ...useEngineSettingsRows(engineSettings), ...useProjectContextRows()];
  // 원격 호스트의 제한된 쓰기이다 (plan 37 A2). 기본은 꺼짐이고 Dots 와 따로 켠다. Dots 클라우드 호스트는 늘 읽기 전용이다.
  const remoteHosts = useDesktopStore(remoteHostKey);
  const writeHosts = useUiStore((state) => state.remoteWriteHosts);
  for (const host of remoteHosts ? remoteHosts.split(",") : []) {
    if (host === DOTS_CLOUD_HOST) continue;
    entries.push({ id: `remote-write-${host}`, group: "connect",
      label: host === "chatgpt-poc" ? t("views.chatgptHost") : host === CLAUDE_HOST ? t("views.claudeHost") : t("views.hostWrites", { host }),
      ...(host === CLAUDE_HOST ? {
        hint: CLAUDE_HINT,
        detail: t("views.claudeHostDetail"),
      } : host === "chatgpt-poc" ? {
        hint: t("views.chatgptHostHint"),
        detail: t("views.chatgptHostDetail"),
      } : {
        hint: t("views.otherHostHint"),
        detail: t("views.otherHostDetail"),
      }),
      control: <input type="checkbox" checked={writeHosts.includes(host)} onChange={(event) => setRemoteHostWrites(host, event.target.checked)}
        aria-label={t("views.hostWrites", { host })} data-testid={`settings-remote-write-${host}`} /> });
  }
  for (const [scope, source] of [["local_user", localExtensions], ["repository", extensions]] as const) {
    if (!source) continue;
    const items = source.items.length ? source.items : extensionPanels.filter(panel => panel.scope === scope).map(panel => ({
      ...panel, enabled: false, desired_enabled: false, compatible: true, lifecycle: "disabled", compatibility_reason: null, error: null, revision: 0, generation: 0,
    }));
    for (const item of items) {
      // 확장을 만드는 사람이 명령줄에서 쓰는 본보기이다. 앱에서 할 수 있는 일이 없다.
      if (item.id === "akra.example") continue;
      const panel = panelForExtension(item.id);
      const scopeName = scope === "local_user" ? t("views.scopeUser") : t("views.scopeRepository");
      const problem = [item.lifecycle === "error" ? t("views.transitionError") : "", source.error || item.error || item.compatibility_reason].filter(Boolean).join(" · ");
      entries.push({ id: item.id, group: "extensions", label: panel?.label ?? item.id,
        hint: `${EXTENSION_HINTS[item.id] ?? t("views.extensionOf", { scope: scopeName })}${problem ? ` ${scopeName} · ${problem}` : ""}`,
        detail: t("views.extensionVersion", { scope: scopeName, version: item.version }),
        control: source.kernel
          ? <ExtensionControl key={`${source.kernel}:${item.id}`} extensions={source} id={item.id} enabled={item.enabled} compatible={item.compatible} lifecycle={item.lifecycle} />
          : scope === "repository" ? <button onClick={() => void chooseFolder?.()}>{t("views.chooseRepository")}</button>
          : <span role="status">{source.error ? t("views.localHostFailed") : t("views.localHostConnecting")}</span>,
      });
    }
  }
  return (
    <dialog ref={dialog} className="settings-modal" aria-label={t("common.settings")} aria-modal="true"
      onCancel={event => { event.preventDefault(); close(); }}
      onKeyDown={keepTabInside}>
      <div className="dialog settings" data-testid="settings">
        <header style={{ "--bar-scale": barScale } as React.CSSProperties}>
          <strong>{t("common.settings")}</strong>
          <button type="button" className="icon-button" title={t("common.close")} onClick={close}>
            <Icon name="close" />
          </button>
        </header>
        <Slot name="settings"><SettingsList entries={entries} chatSetup={chatSetup} remoteHosts={remoteHosts} writeHosts={writeHosts} /></Slot>
      </div>
    </dialog>
  );
}
