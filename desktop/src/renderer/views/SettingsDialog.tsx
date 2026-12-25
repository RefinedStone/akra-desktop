// 설정 화면이다 (plan 26 S1, plan 52). 앱 창을 모두 쓴다. 묶음이 한 번에 이어지고 왼쪽 목차가 지금 자리를 따라온다.
// 값은 main 이 저장하고 모든 창에 적용한다. 찾는 칸은 항목의 이름, 설명, 묶음 이름에서 찾는다.
import { isValidElement, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { AuxiliaryKindUsage, AuxiliaryUsageSnapshot, TokenObservation } from "../session/auxiliaryUsage";

import { type AppSettings, DEFAULT_SETTINGS, type FontArea, type KeepAwakeMode, MAX_FONT_PX, MIN_FONT_PX, type NotificationMode } from "../../shared/settings";
import { Icon, type IconName } from "../design/icons";
import type { RepositoryExtensions } from "../extensions/repositoryExtensions";
import { extensionPanels, panelForExtension } from "../extensions/registry";
import { CLAUDE_HOST } from "../session/desktopSession";
import { updateSettings, useSettings } from "../session/settingsStore";
import { matchesSetting } from "../session/settingsView";
import { DOTS_CLOUD_HOST, MOD_KEY, openPanel, type SettingsGroupId, setRemoteHostWrites, toggleTheme, useUiStore } from "../session/uiStore";
import { remoteHostKey, useDesktopStore } from "../session/desktopStore";
import { BODY_ZOOM_SCOPES, nextZoom, OTHER_ZOOM_SCOPES, panelZoomScope, SHELL_ZOOM_SCOPES, type ZoomScope } from "../../shared/zoom";
import { panels } from "../extensions/panelDefinitions";
import { useZoomFactor, zoomTargetLabel } from "./useZoom";
import { Slot } from "../slots";
import { delegatedChatSettingsText, useDelegatedChatSettings } from "./useDelegatedChatSettings";

/** 설정의 묶음이다 (plan 52). 화면에 이 순서로 보인다. */
const SETTINGS_GROUPS: readonly { id: SettingsGroupId; name: string; icon: IconName }[] = [
  { id: "screen", name: "화면", icon: "sun" },
  { id: "chat", name: "대화와 AI", icon: "message" },
  { id: "connect", name: "연결", icon: "globe" },
  { id: "notify", name: "알림과 전원", icon: "clock" },
  { id: "extensions", name: "확장", icon: "grid" },
];

/** 설정 항목 하나이다. `hint` 는 늘 보인다: 비용과 권한의 경고는 여기에 적는다. `detail` 은 "자세히" 를 누르면 보인다. */
interface SettingRow {
  id: string;
  group: SettingsGroupId;
  label: string;
  hint: string;
  detail?: string;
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
      <button type="button" className="icon-button" aria-label={`${label} 줄이기`} onClick={() => onStep(-1)} disabled={!canDecrease}>
        <Icon name="minus" size={14} />
      </button>
      <button type="button" className="stepper-value" title="기본값으로" onClick={onReset} data-testid={`${testId}-value`}>
        {value}
      </button>
      <button type="button" className="icon-button" aria-label={`${label} 늘리기`} onClick={() => onStep(1)} disabled={!canIncrease}>
        <Icon name="plus" size={14} />
      </button>
    </div>
  );
}

const FONT_ROWS: readonly (readonly [FontArea, string, string])[] = [
  ["ui", "UI 글자 크기", "사이드바, 단추, 패널의 글자"],
  ["reading", "대화 글자 크기", "내 메시지와 에이전트의 답"],
  ["code", "코드와 diff 글자 크기", "코드 블록, 명령 출력, 변경 보기"],
  ["terminal", "터미널 글자 크기", "아래 터미널의 글자"],
];

const NOTIFICATION_MODES: readonly (readonly [NotificationMode, string])[] = [
  ["off", "끄기"],
  ["background", "창이 뒤에 있을 때만"],
  ["always", "항상"],
];

const KEEP_AWAKE_MODES: readonly (readonly [KeepAwakeMode, string])[] = [
  ["off", "끄기"],
  ["working", "일할 때만"],
  ["on", "항상"],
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
      <select value={scope} onChange={(event) => setScope(event.target.value as ZoomScope)} aria-label="확대할 영역" data-testid="settings-zoom-scope">
        {ZOOM_TARGETS.map((target) => <option key={target} value={target}>{zoomTargetLabel(target)}</option>)}
      </select>
      <Stepper value={`${Math.round(factor * 100)}%`} label={`${zoomTargetLabel(scope)} 확대`} onStep={(delta) => window.akra.zoom.step(scope, delta === 1 ? "in" : "out")} onReset={() => window.akra.zoom.step(scope, "reset")} canDecrease={nextZoom(factor, "out") !== factor} canIncrease={nextZoom(factor, "in") !== factor} testId="settings-zoom" />
    </div>
  );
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
        aria-label="ChatGPT 위임" data-testid="settings-delegated-chat" />
      {state?.enabled ? "켜짐" : "꺼짐"}
    </label>
    <p className="muted" role="status" data-testid="settings-delegated-chat-status">{delegatedChatSettingsText(state)}</p>
    {state?.reason === "settings_save_failed" && <button type="button" disabled={changing}
      onClick={() => void setEnabled(false)}>끄기 다시 저장</button>}
    {retryConnection && <button type="button" disabled={changing}
      onClick={() => void setEnabled(true)}>다시 연결</button>}
    {error && <p role="alert">{error}</p>}
  </div>;
}

function AuxiliaryStatus({ kind }: { kind: "title" | "nextPrompt" }) {
  const capability = useDesktopStore(state => state.gateway?.conversationAuxiliary);
  const label = capability?.[kind] !== true ? "미지원 / 설정 안 됨"
    : capability.backend === "codex" ? "Codex 인증 경로 설정됨 (실험적)"
    : "별도 API 설정됨";
  return <span className="muted">{label}</span>;
}

function formatObservedTokens(tokens: TokenObservation, settled: number): string {
  if (tokens.knownTotal === null) return "미확인";
  const partial = tokens.partialCalls ?? 0;
  return `${partial > 0 ? "최소 " : ""}${tokens.knownTotal.toLocaleString()} (${tokens.knownCalls}/${settled}건 확인${partial > 0 ? ` · 부분 관측 ${partial}건` : ""})`;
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
    <div>요청 {usage.requests}건 · 보조 추론 진입 {usage.providerEntries}건 · 종료 {settled}건</div>
    <div>생성 후보 {count("candidate")} · 무제안 {count("noCandidate")} · 실패 {failures} · 취소 {count("cancelled")} · 생략 {skipped}</div>
    <div>생략: 부적격 {count("ineligible")} · 미지원 {count("unsupported")} · 사용 중 {count("busy")} · 중복/한도 {count("alreadyAttempted")} · 예산 초과 {count("budgetExhausted")}</div>
    <div>실패: 출력 {count("invalidOutput")} · 연결/준비 {count("unavailable")} · 시간 초과 {count("timeout")} · 불완전 {count("incomplete")} · 거절 {count("refused")} · 제공자 오류 {count("providerError")} · 요청 제한 {count("rateLimited")}</div>
    <div>진입 전 대기 {pending} · 추론 진행 중 {inFlight}</div>
    <div>입력 {formatObservedTokens(usage.inputTokens, settled)} · 출력 {formatObservedTokens(usage.outputTokens, settled)}</div>
    <div>캐시 입력(입력에 포함) {formatObservedTokens(usage.cachedTokens, settled)}</div>
    <div>처리 시간 p50 / p95: {usage.latencyMs.p50 ?? "미확인"} / {usage.latencyMs.p95 ?? "미확인"} ms</div>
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
  if (!read || !supported || connection?.phase !== "connected") return <span className="muted">미지원 / 설정 안 됨</span>;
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
    <button type="button" disabled={phase === "loading"} onClick={() => void refresh()}>사용량 조회</button>
    <div role="status" className="muted">{phase === "loading" ? "조회 중…" : phase === "unavailable" ? "조회 불가 (0원으로 간주하지 않음)" : phase === "ready" ? "Gateway 시작 이후 관측값 · 실제 청구액 아님" : "현재 Gateway 프로세스만 집계"}</div>
    {usage && <><p className="muted">생성 후보 수는 실제 표시·수락·전송 수가 아닙니다.</p><AuxiliaryUsageLine label="제목" usage={usage.title}/><AuxiliaryUsageLine label="다음 입력" usage={usage.nextPrompt}/></>}
  </div>;
}

function settingsRows(settings: AppSettings, theme: string, readAuxiliaryUsage?: (signal: AbortSignal) => Promise<AuxiliaryUsageSnapshot | null>): SettingRow[] {
  const fontRows = FONT_ROWS.map<SettingRow>(([area, label, hint]) => {
    const size = settings.fonts[area];
    const setSize = (next: number) => updateSettings({ fonts: { [area]: next } });
    return {
      id: `font-${area}`,
      group: "screen",
      label,
      hint,
      control: <Stepper value={`${size}px`} label={label} onStep={(delta) => setSize(size + delta)} onReset={() => setSize(DEFAULT_SETTINGS.fonts[area])} canDecrease={size > MIN_FONT_PX} canIncrease={size < MAX_FONT_PX} testId={`settings-font-${area}`} />,
    };
  });
  return [
    {
      id: "theme",
      group: "screen",
      label: "밝기",
      hint: "밝은 화면 또는 어두운 화면",
      control: (
        <Segmented
          value={theme}
          options={[
            ["light", "밝게"],
            ["dark", "어둡게"],
          ]}
          onChange={(next) => next !== theme && toggleTheme()}
          testId="settings-theme"
        />
      ),
    },
    {
      id: "zoom",
      group: "screen",
      label: "확대",
      hint: "영역마다 배율이 따로 있습니다.",
      detail: `${MOD_KEY}+ · ${MOD_KEY}− · ${MOD_KEY}0 은 포커스한 영역을, ${MOD_KEY}휠은 포인터 아래 영역을 바꾼다. 사이드바와 위 막대는 여기서만 바꾼다`,
      control: <ZoomControl />,
    },
    ...fontRows,
    {
      id: "conversation-detail",
      group: "chat",
      label: "대화 보기 수준",
      hint: "자세히는 도구 호출과 결과를 펼쳐 둡니다.",
      control: <Segmented value={settings.conversationDetail}
        options={[["normal", "보통"], ["detailed", "자세히"]]}
        onChange={conversationDetail => updateSettings({ conversationDetail })} testId="settings-conversation-detail" />,
    },
    {
      id: "auto-title",
      group: "chat",
      label: "AI 대화 제목",
      hint: "대화 제목을 AI 가 제안합니다. 사용량이나 API 비용이 들 수 있습니다.",
      detail: "기본은 꺼짐입니다. Codex 인증 경로 또는 별도 OpenAI API 모델을 Gateway에 명시적으로 설정합니다. Codex 사용량 또는 API 비용이 발생할 수 있습니다. 서버 이름은 직접 검토·저장할 때만 바뀝니다.",
      control: <AuxiliaryStatus kind="title" />,
    },
    {
      id: "next-prompt",
      group: "chat",
      label: "다음 입력 예측",
      hint: "다음에 쓸 말을 제안합니다. 사용량이나 API 비용이 들 수 있습니다.",
      detail: "기본은 꺼짐입니다. 설정한 Codex 인증 경로 또는 별도 OpenAI API로 다음 입력을 제안합니다. Tab으로 초안에만 넣으며 Codex 사용량 또는 API 비용이 발생할 수 있습니다.",
      control: <AuxiliaryStatus kind="nextPrompt" />,
    },
    {
      id: "auxiliary-usage",
      group: "chat",
      label: "보조 AI 사용량",
      hint: "제목과 다음 입력이 쓴 토큰과 시간입니다.",
      detail: "제목과 다음 입력의 관측 토큰·처리 시간입니다. 누락된 사용량은 미확인으로 표시하며 Gateway 재시작 시 초기화됩니다.",
      control: <AuxiliaryUsageControl read={readAuxiliaryUsage} />,
    },
    {
      id: "delegated-chat",
      group: "connect",
      label: "ChatGPT 위임",
      hint: "고른 지시를 이 PC 의 ChatGPT 계정으로 보냅니다.",
      detail: "선택한 지시를 이 PC의 ChatGPT 계정으로 보냅니다. 켜기 전에 내용을 확인합니다. 끄면 새 전송을 막고, 이미 보낸 요청의 기록은 유지합니다. 같은 사용자의 모든 창에 적용됩니다.",
      control: <DelegatedChatControl />,
    },
    {
      id: "agent-ui",
      group: "chat",
      label: "AI 화면 조작",
      hint: "AI 가 이 앱의 허용한 칸을 채우고 화면을 엽니다.",
      detail: "새로 만들거나 다시 연 대화에 화면 조작 도구를 등록합니다. 끄면 기존 대화에서도 새 화면 조작·질문·뷰 요청을 거절합니다. 허용한 칸의 값과 이미 받은 질문·뷰는 대화 기록에 남습니다.",
      control: (
        <input type="checkbox" checked={settings.agentUi} onChange={(event) => updateSettings({ agentUi: event.target.checked })} aria-label="AI 화면 조작" data-testid="settings-agent-ui" />
      ),
    },
    {
      id: "notify-mode",
      group: "notify",
      label: "운영체제 알림",
      hint: "턴 완료, 실패, 승인 요청, dot 의 답을 알린다",
      control: <Segmented value={settings.notifications.mode} options={NOTIFICATION_MODES} onChange={(mode) => updateSettings({ notifications: { mode } })} testId="settings-notify-mode" />,
    },
    {
      id: "notify-sound",
      group: "notify",
      label: "알림 소리",
      hint: "알림을 보일 때 소리를 낸다",
      control: (
        <input type="checkbox" checked={settings.notifications.sound} onChange={(event) => updateSettings({ notifications: { sound: event.target.checked } })} aria-label="알림 소리" data-testid="settings-notify-sound" />
      ),
    },
    {
      id: "keep-awake",
      group: "notify",
      label: "잠자기 방지",
      hint: "에이전트가 일하는 동안 컴퓨터가 잠들지 않게 한다. 화면은 꺼질 수 있다",
      control: <Segmented value={settings.keepAwake} options={KEEP_AWAKE_MODES} onChange={(keepAwake) => updateSettings({ keepAwake })} testId="settings-keep-awake" />,
    },
  ];
}

function ExtensionControl({ extensions, id, enabled, compatible, lifecycle }: { extensions: RepositoryExtensions; id: string; enabled: boolean; compatible: boolean; lifecycle: string }) {
  const [error, setError] = useState("");
  const panel = panelForExtension(id);
  return <div>
    <div className="segmented">
      <button disabled={!extensions.ready || (!compatible && !enabled) || extensions.pending.includes(id) || lifecycle === "disabling"} aria-pressed={enabled} onClick={async () => {
        setError("");
        try { await extensions.configure(id, !enabled); } catch (failure) { setError(String(failure)); }
      }}>{extensions.pending.includes(id) ? "상태 변경 중…" : lifecycle === "disabling" ? "끄는 중…" : enabled ? "끄기" : "켜기"}</button>
      {enabled && lifecycle === "enabled" && extensions.enabledIds.includes(id) && panel && <button onClick={() => openPanel(panel.id)}>열기</button>}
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
          {row.detail && !full && <> <button type="button" className="settings-more" aria-expanded={open} aria-label={`${row.label} ${open ? "접기" : "자세히"}`} onClick={() => setOpen(!open)}>{open ? "접기" : "자세히"}</button></>}
        </span>
        {row.detail && (full || open) && <span className="muted settings-detail">{row.detail}</span>}
      </div>
      {row.control}
    </Row>
  );
}

/** 왼쪽 목차와 모든 묶음이다. */
function SettingsList({ entries, chatSetup, remoteHosts, writeHosts }: { entries: readonly SettingRow[]; chatSetup?: ChatSetup | null; remoteHosts: string; writeHosts: readonly string[] }) {
  const start = useUiStore((state) => state.settingsGroup);
  const [query, setQuery] = useState(chatSetup ? "chatgpt-poc" : "");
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
  const setupVisible = chatSetup && query === "chatgpt-poc";
  const rows = entries.filter(row => setupVisible ? row.id === "remote-write-chatgpt-poc"
    : matchesSetting([SETTINGS_GROUPS.find(({ id }) => id === row.group)!.name, row.label, row.hint, row.detail ?? ""], query));
  return <div className="settings-page">
    <nav className="settings-nav" aria-label="설정 묶음">
      <div className="palette-input">
        <Icon name="search" />
        <input aria-label="설정 찾기" value={query} placeholder="설정 찾기" onChange={(event) => setQuery(event.target.value)} data-testid="settings-search" />
      </div>
      {SETTINGS_GROUPS.map(({ id, name, icon }) => (
        <button key={id} type="button" aria-current={!query && id === current ? "true" : undefined} disabled={!!query} onClick={() => go(id)} data-testid={`settings-nav-${id}`}>
          <Icon name={icon} size={14} />{name}
        </button>
      ))}
    </nav>
    <div className="settings-body" ref={body} onScroll={follow}>
      {setupVisible && <section className="chat-setup">
        <h3>{chatSetup.label}</h3>
        {!remoteHosts.split(",").includes("chatgpt-poc") ? <p role="status">
          Gateway에 ChatGPT가 없습니다. ChatGPT 기능을 켠 Gateway에 연결하세요.
          <details><summary>연결 방법</summary>Gateway 시작 환경에 <code>AKRA_CHATGPT_SHIM=1</code>을 설정하세요.</details>
        </p> : !writeHosts.includes("chatgpt-poc")
          ? <p>아래에서 쓰기를 허용하면 이 기기에서 ChatGPT 대화와 목표를 시작할 수 있습니다.</p>
          : chatSetup.connected ? <button type="button" className="button primary" onClick={chatSetup.next}>실행 위치 선택</button>
          : <p role="status">ChatGPT 연결을 기다립니다. Gateway 상태를 확인하세요.</p>}
      </section>}
      {SETTINGS_GROUPS.map(({ id, name }) => {
        const mine = rows.filter((row) => row.group === id);
        return mine.length > 0 && <section key={id} data-group={id}>
          <h3>{name}</h3>
          {mine.map((row) => <SettingItem key={row.id} row={row} full={!!setupVisible} />)}
        </section>;
      })}
      {rows.length === 0 && !setupVisible && <p className="empty-row">찾는 설정이 없습니다</p>}
    </div>
  </div>;
}

/** 확장이 하는 일이다. 모델 사용량을 쓰면 적는다. */
const EXTENSION_HINTS: Partial<Record<string, string>> = {
  "akra.tech-blog": "이 저장소의 작업으로 기술 블로그 글을 자동으로 만듭니다. 모델 사용량을 씁니다.",
  "akra.storage-analysis": "이 PC 의 저장 공간을 봅니다. 같은 사용자의 다른 창에도 적용됩니다.",
};

export function SettingsDialog({ extensions, localExtensions, chooseFolder, readAuxiliaryUsage, chatSetup }: {
  chatSetup?: ChatSetup | null;
  extensions?: RepositoryExtensions; localExtensions?: RepositoryExtensions; chooseFolder?: () => Promise<void>; readAuxiliaryUsage?: (signal: AbortSignal) => Promise<AuxiliaryUsageSnapshot | null> } = {}) {
  const settings = useSettings();
  const theme = useUiStore((state) => state.theme);
  const barScale = useZoomFactor("topbar");
  const close = () => useUiStore.setState({ overlay: null });
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const node = dialog.current!;
    const trigger = document.activeElement;
    node.showModal();
    node.querySelector<HTMLInputElement>(".palette-input input")?.focus();
    return () => {
      node.close();
      if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus({ preventScroll: true });
    };
  }, []);
  const entries = settingsRows(settings, theme, readAuxiliaryUsage);
  // 원격 호스트의 제한된 쓰기이다 (plan 37 A2). 기본은 꺼짐이고 Dots 와 따로 켠다. Dots 클라우드 호스트는 늘 읽기 전용이다.
  const remoteHosts = useDesktopStore(remoteHostKey);
  const writeHosts = useUiStore((state) => state.remoteWriteHosts);
  for (const host of remoteHosts ? remoteHosts.split(",") : []) {
    if (host === DOTS_CLOUD_HOST) continue;
    entries.push({ id: `remote-write-${host}`, group: "connect",
      label: host === "chatgpt-poc" ? "ChatGPT 대화와 목표" : host === CLAUDE_HOST ? "Claude Code 대화" : `${host} 쓰기 허용`,
      ...(host === CLAUDE_HOST ? {
        hint: "claude CLI 로 대화합니다. 그 계정의 사용량을 쓰고, 파일은 묻지 않고 고칩니다.",
        detail: "이 PC 에 로그인한 claude CLI 를 씁니다. 명령은 작업 폴더만 쓸 수 있고 네트워크가 없는 sandbox 에서 실행합니다. 밖에서 실행하기 전에는 묻습니다.",
      } : host === "chatgpt-poc" ? {
        hint: "대화와 목표를 보냅니다. 도구는 Akra 의 승인과 sandbox 없이 실행됩니다.",
        detail: "chatgpt-poc 호스트의 쓰기 허용입니다. 대화 전송·중단과 목표 실행을 허용합니다. GitHub 이슈 발행은 미리보기 후 별도로 확인합니다.",
      } : {
        hint: "새 대화, 보내기, 중단만 보냅니다. 도구는 Akra 의 승인과 sandbox 없이 실행됩니다.",
        detail: "승인 요청에는 답하지 않습니다. Dots 와 따로 켭니다.",
      }),
      control: <input type="checkbox" checked={writeHosts.includes(host)} onChange={(event) => setRemoteHostWrites(host, event.target.checked)}
        aria-label={`${host} 쓰기 허용`} data-testid={`settings-remote-write-${host}`} /> });
  }
  for (const [scope, source] of [["local_user", localExtensions], ["repository", extensions]] as const) {
    if (!source) continue;
    const items = source.items.length ? source.items : extensionPanels.filter(panel => panel.scope === scope).map(panel => ({
      ...panel, enabled: false, desired_enabled: false, compatible: true, lifecycle: "disabled", compatibility_reason: null, error: null, revision: 0, generation: 0,
    }));
    for (const item of items) {
      const panel = panelForExtension(item.id);
      const scopeName = scope === "local_user" ? "이 PC · 현재 사용자" : "현재 저장소";
      const problem = [item.lifecycle === "error" ? "전환 오류" : "", source.error || item.error || item.compatibility_reason].filter(Boolean).join(" · ");
      entries.push({ id: item.id, group: "extensions", label: panel?.label ?? item.id,
        hint: `${EXTENSION_HINTS[item.id] ?? `${scopeName}의 확장입니다.`}${problem ? ` ${scopeName} · ${problem}` : ""}`,
        detail: `${scopeName} · 버전 ${item.version}`,
        control: source.kernel
          ? <ExtensionControl key={`${source.kernel}:${item.id}`} extensions={source} id={item.id} enabled={item.enabled} compatible={item.compatible} lifecycle={item.lifecycle} />
          : scope === "repository" ? <button onClick={() => void chooseFolder?.()}>저장소 선택</button>
          : <span role="status">{source.error ? "로컬 호스트 연결 실패" : "로컬 호스트 연결 중…"}</span>,
      });
    }
  }
  return (
    <dialog ref={dialog} className="settings-modal" aria-label="설정" aria-modal="true"
      onCancel={event => { event.preventDefault(); close(); }}
      onKeyDown={event => {
        if (event.key !== "Tab" || event.defaultPrevented) return;
        const items = [...event.currentTarget.querySelectorAll<HTMLElement>(
          "button, input, select, textarea, a[href], summary, [tabindex]",
        )].filter(item => !item.matches(":disabled") && item.tabIndex >= 0 && item.getClientRects().length);
        const first = items[0], last = items.at(-1);
        if (first && last && document.activeElement === (event.shiftKey ? first : last)) {
          event.preventDefault();
          (event.shiftKey ? last : first).focus();
        }
      }}>
      <div className="dialog settings" data-testid="settings">
        <header style={{ "--bar-scale": barScale } as React.CSSProperties}>
          <strong>설정</strong>
          <button type="button" className="icon-button" title="닫기" onClick={close}>
            <Icon name="close" />
          </button>
        </header>
        <Slot name="settings"><SettingsList entries={entries} chatSetup={chatSetup} remoteHosts={remoteHosts} writeHosts={writeHosts} /></Slot>
      </div>
    </dialog>
  );
}
