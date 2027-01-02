// 화면 오른쪽의 브라우저 패널이다 (R3). 주소 줄과 메뉴(즐겨찾기, 프로필)는 여기서 그리고, 페이지는 main 의
// WebContentsView 가 아래 빈 자리 위에 그린다. 그래서 이 자리의 위치와 크기를 바뀔 때마다 main 에 알린다.
import { type FormEvent, useEffect, useLayoutEffect, useRef, useState } from "react";

import type { BrowserBridge, BrowserPreset, BrowserSettings, BrowserState } from "../../shared/bridge";
import type { BrowserAgentState } from "../../shared/browserAgent";
import { t } from "../../shared/i18n";
import { MenuItem, PopMenu } from "../design/PopMenu";
import { T } from "../design/T";
import { openFailure } from "./openFailure";
import { profileIdFromName } from "./profileId";
import { AgentArmedMark } from "../agentUi/AgentArmedMark";
import { AgentFillMark } from "../agentUi/AgentFillMark";
import { useArmedAction } from "../agentUi/invoke";
import { useViewingLocation } from "../conversation/viewingLocation";
import { closePanel } from "../session/uiStore";

const MAX_NAME = 60;
/** 이름이 같은 페이지를 구별하는 글이다. 주소의 나머지에는 토큰이 있을 수 있다. */
const placeOf = (url: string) => { const { host, pathname } = new URL(url); return pathname === "/" ? host : host + pathname; };

// 팔레트, 단축키 창, 설정 창 같은 대화 상자이다. 페이지는 main 의 보기라서 이것들보다 위에 그려진다.
const OVERLAY_SELECTOR = ".overlay, dialog[open], :popover-open";

/** 대화 상자가 열려 있는지 본다. 열린 동안 보기를 숨긴다. 숨기면 main 이 에이전트 조작을 일시 정지한다. */
function useCoveredByOverlay(): boolean {
  const [covered, setCovered] = useState(() => document.querySelector(OVERLAY_SELECTOR) !== null);
  useEffect(() => {
    const update = () => setCovered(document.querySelector(OVERLAY_SELECTOR) !== null);
    const observer = new MutationObserver(update);
    observer.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["open", "class"] });
    // popover의 열림 상태는 DOM 속성에 반영되지 않는다. toggle은 버블링하지 않는다.
    document.addEventListener("toggle", update, true);
    update();
    return () => {
      document.removeEventListener("toggle", update, true);
      observer.disconnect();
    };
  }, []);
  return covered;
}

/** 이 창에서 마지막으로 쓴 프로필이다. 다른 프로필로 다시 열면 main 이 보던 페이지를 닫는다. */
let lastProfile: string | null = null;

export function BrowserPanel({ bridge, threadId, onStartConversation }: {
  bridge: BrowserBridge;
  threadId: string | null;
  onStartConversation(): Promise<void>;
}) {
  const slotRef = useRef<HTMLDivElement>(null);
  const goRef = useRef<HTMLButtonElement>(null);
  const [settings, setSettings] = useState<BrowserSettings | null>(null);
  const [profileId, setProfileId] = useState("default");
  const [state, setState] = useState<BrowserState | null>(null);
  const [address, setAddress] = useState("");
  const [editingAddress, setEditingAddress] = useState(false);
  const goArmed = useArmedAction("browser/go");
  const [message, setMessage] = useState<string | null>(null);
  /** 새 프로필의 이름이다. 쓰지 않으면 null 이다. */
  const [newProfile, setNewProfile] = useState<string | null>(null);
  /** 지울지 묻는 프로필이다. */
  const [removing, setRemoving] = useState<string | null>(null);
  const [agent, setAgent] = useState<BrowserAgentState | null>(null);
  const [agentBusy, setAgentBusy] = useState(false);
  const pageUrl = state?.url && state.url !== "about:blank" ? state.url : null;
  useViewingLocation("browser", pageUrl ? { kind: "browser", url: pageUrl, title: state?.title || null } : null);

  useEffect(() => {
    let current = true;
    let received = false;
    const unsubscribe = bridge.agent.onState((next) => {
      received = true;
      if (current) setAgent(next);
    });
    void bridge.agent.status().then((next) => {
      if (current && !received) setAgent(next);
    }, (error: unknown) => {
      if (current) setMessage(error instanceof Error ? error.message : String(error));
    });
    return () => {
      current = false;
      unsubscribe();
    };
  }, [bridge, threadId]);

  const agentAction = async (action: () => Promise<void>) => {
    setAgentBusy(true);
    setMessage(null);
    try {
      await action();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : String(error));
    } finally {
      setAgentBusy(false);
    }
  };
  const matchingAgent = threadId !== null && agent?.threadId === threadId;
  const canPause = matchingAgent && (agent?.phase === "active" || agent?.phase === "handoff");
  const canResume = matchingAgent && (agent?.phase === "paused" || agent?.phase === "handoff");
  const agentLabel = !agent ? t("browser.agentChecking") : !matchingAgent && agent.phase !== "unavailable"
    ? t("browser.agentNotHere")
    : ({ idle: t("browser.agentIdle"), active: t("browser.agentActive"), paused: t("browser.agentPaused"), handoff: t("browser.agentHandoff"), unavailable: t("browser.agentUnavailable") } as const)[agent.phase];

  const bounds = () => {
    const rect = slotRef.current?.getBoundingClientRect();
    return rect ? { x: rect.left, y: rect.top, width: rect.width, height: rect.height } : { x: 0, y: 0, width: 0, height: 0 };
  };

  useEffect(() => {
    void bridge.loadSettings().then((loaded) => {
      setSettings(loaded);
      setProfileId((loaded.profiles.find(({ id }) => id === lastProfile) ?? loaded.profiles[0])?.id ?? "default");
    });
    const unsubscribe = bridge.onState((next) => {
      if ("closeRequested" in next) {
        closePanel();
        return;
      }
      if ("settingsChanged" in next) {
        void bridge.loadSettings().then((loaded) => {
          setSettings(loaded);
          setProfileId((current) => loaded.profiles.some((profile) => profile.id === current) ? current : loaded.profiles[0]!.id);
        });
        return;
      }
      setState(next);
    });
    return () => {
      unsubscribe();
      bridge.hide();
    };
  }, [bridge]);

  useEffect(() => { if (settings) lastProfile = profileId; }, [settings, profileId]);

  const covered = useCoveredByOverlay();

  // 프로필이 정해지면(또는 바뀌면) 그 프로필의 세션으로 보기를 연다. 대화 상자가 닫히면 같은 페이지를 다시 보인다.
  useLayoutEffect(() => {
    if (!settings) return;
    if (covered) {
      bridge.hide();
      return;
    }
    void bridge.show(profileId, bounds(), null).then(setState);
  }, [bridge, settings, profileId, covered]);

  // 자리의 크기나 위치가 바뀌면 보기도 옮긴다.
  useEffect(() => {
    const slot = slotRef.current;
    if (!slot) return;
    const update = () => bridge.setBounds(bounds());
    const observer = new ResizeObserver(update);
    observer.observe(slot);
    window.addEventListener("resize", update);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", update);
    };
  }, [bridge]);

  useEffect(() => {
    if (!editingAddress) setAddress(state?.url && state.url !== "about:blank" ? state.url : "");
  }, [state?.url, editingAddress]);

  const open = async (url: string, targetProfile = profileId) => {
    setMessage(null);
    if (targetProfile !== profileId) {
      setProfileId(targetProfile);
      setState(await bridge.show(targetProfile, bounds(), url));
      return;
    }
    if (!(await bridge.navigate(url))) setMessage(t("browser.onlyHttp"));
  };

  const command = (name: Parameters<typeof bridge.command>[0]) => {
    setMessage(null);
    bridge.command(name);
  };

  const submitAddress = (event: FormEvent) => {
    event.preventDefault();
    setEditingAddress(false);
    void open(address);
  };

  /** 다른 창이 바꾼 것을 덮지 않게 저장된 것을 다시 읽어 고친다. 저장하지 못하면 false 이다. */
  const save = async (change: (saved: BrowserSettings) => BrowserSettings): Promise<boolean> => {
    try {
      setSettings(await bridge.saveSettings(change(await bridge.loadSettings())));
      return true;
    } catch (error) {
      setMessage(t("browser.saveFailed", { reason: error instanceof Error ? error.message : String(error) }));
      return false;
    }
  };
  const isHere = (preset: BrowserPreset) => preset.url === pageUrl && preset.profileId === profileId;
  const isFavorite = settings?.presets.some(isHere) ?? false;
  const toggleFavorite = () => {
    if (!pageUrl) return;
    const name = (state?.title.trim() || placeOf(pageUrl)).slice(0, MAX_NAME);
    void save((saved) => ({ ...saved, presets: isFavorite ? saved.presets.filter((preset) => !isHere(preset)) : [...saved.presets.filter((preset) => !isHere(preset)), { name, url: pageUrl, profileId }] }));
  };
  const addProfile = async (name: string) => {
    let id = "";
    const saved = await save((before) => {
      id = profileIdFromName(name, before.profiles.map((profile) => profile.id));
      return { ...before, profiles: [...before.profiles, { id, name }] };
    });
    if (saved) setProfileId(id);
  };
  const removeProfile = async (id: string) => {
    setRemoving(null);
    // main 이 이 프로필의 페이지를 모든 창에서 닫고 알린다. 화면은 그때 다른 프로필로 옮긴다.
    try {
      await bridge.removeProfile(id);
    } catch (error) {
      setMessage(t("browser.deleteFailed", { reason: error instanceof Error ? error.message : String(error) }));
    }
  };
  const profileName = (id: string) => settings?.profiles.find((profile) => profile.id === id)?.name ?? id;
  const severalProfiles = (settings?.profiles.length ?? 0) > 1;
  const favorite = (preset: BrowserPreset) => (
    <span className="browser-favorite" title={preset.url}>
      {preset.name}<span className="muted">{placeOf(preset.url)}{severalProfiles && ` · ${profileName(preset.profileId)}`}</span>
    </span>
  );
  const startConversation = () => void agentAction(onStartConversation);

  return (
    <aside className="browser-panel" data-testid="browser-panel">
      <div className="browser-toolbar">
        {profileId !== settings?.profiles[0]?.id && <span className="chip" title={t("browser.profileHint")} data-testid="browser-profile">{profileName(profileId)}</span>}
      {/* 주소 칸은 입력만으로 이동하지 않는다. 이동은 "이동"(Enter)이라 commit 이다 (plan 36 §5.3). 뒤로·앞으로·새로 고침·프리셋·프로필은 바로 적용되므로 붙이지 않는다. */}
      <form className="browser-go" onSubmit={submitAddress} data-agent-surface="browser" data-agent-target={profileId}>
        <button type="button" onClick={() => command("back")} disabled={!state?.canGoBack} aria-label={t("browser.back")}>
          ←
        </button>
        <button type="button" onClick={() => command("forward")} disabled={!state?.canGoForward} aria-label={t("browser.forward")}>
          →
        </button>
        <button type="button" onClick={() => command(state?.loading ? "stop" : "reload")} aria-label={state?.loading ? t("browser.stop") : t("common.refresh")}>
          {state?.loading ? "×" : "↻"}
        </button>
        <input
          className="browser-address"
          value={address}
          onChange={(event) => {
            setEditingAddress(true);
            setAddress(event.target.value);
          }}
          // "이동"으로 옮겨 가는 포커스는 편집을 끝내지 않는다. 끝내면 submit 전에 주소가 지금 페이지로 되돌아간다.
          onBlur={(event) => { if (event.relatedTarget !== goRef.current) setEditingAddress(false); }}
          placeholder={t("browser.addressExample")}
          aria-label={t("browser.address")}
          data-testid="browser-address"
          data-agent-field="address"
          data-agent-redact="url"
        />
        <AgentFillMark name="browser/address" />
        <button type="submit" ref={goRef} className={goArmed ? "agent-armed" : undefined} data-agent-action="go" data-agent-class="commit" data-testid="browser-go">{t("browser.go")}</button>
        <AgentArmedMark name="browser/go" />
      </form>
        <button type="button" onClick={toggleFavorite} disabled={!pageUrl} aria-pressed={isFavorite} aria-label={t("browser.favorites")} title={isFavorite ? t("browser.removeFavorite") : t("browser.addFavorite")} data-testid="browser-favorite">{isFavorite ? "★" : "☆"}</button>
        <PopMenu name={t("browser.menu")} icon="more" testId="browser-menu">{(close) => <div className="browser-menu">
          <h4>{t("browser.favorites")}</h4>
          {settings?.presets.length === 0 && <p className="muted">{t("browser.favoritesHint")}</p>}
          {settings?.presets.map((preset) => (
            <div key={`${preset.profileId} ${preset.url}`} className="browser-menu-row">
              <MenuItem testId="browser-menu-favorite" onClick={() => { close(); void open(preset.url, preset.profileId); }}>{favorite(preset)}</MenuItem>
              <button type="button" aria-label={t("browser.removeNamed", { name: preset.name })} title={t("browser.removeFavorite")} data-testid="browser-favorite-remove"
                onClick={() => void save((saved) => ({ ...saved, presets: saved.presets.filter((other) => other.url !== preset.url || other.profileId !== preset.profileId) }))}>×</button>
            </div>
          ))}
          <hr />
          <h4>{t("browser.profiles")}</h4>
          {settings?.profiles.map((profile) => removing === profile.id ? (
            <div key={profile.id} className="browser-menu-row" role="group" aria-label={t("browser.deleteNamed", { name: profile.name })}>
              <p>{t("browser.deleteHint", { name: profile.name })}</p>
              <button type="button" autoFocus onClick={() => void removeProfile(profile.id)} data-testid="browser-profile-remove-confirm">{t("browser.delete")}</button>
              <button type="button" onClick={() => setRemoving(null)}>{t("common.cancel")}</button>
            </div>
          ) : (
            <div key={profile.id} className="browser-menu-row">
              <MenuItem on={profile.id === profileId} testId="browser-menu-profile" onClick={() => { close(); setProfileId(profile.id); }}>{profile.name}</MenuItem>
              {severalProfiles && <button type="button" aria-label={t("browser.deleteNamed", { name: profile.name })} title={t("browser.deleteProfile")} onClick={() => setRemoving(profile.id)} data-testid="browser-profile-remove">×</button>}
            </div>
          ))}
          {newProfile === null
            ? <MenuItem icon="plus" testId="browser-add-profile" onClick={() => setNewProfile("")}>{t("browser.newProfile")}</MenuItem>
            : <form className="browser-menu-row" onSubmit={(event) => { event.preventDefault(); const name = newProfile.trim(); setNewProfile(null); if (name) { close(); void addProfile(name); } }}>
              <input autoFocus value={newProfile} maxLength={MAX_NAME} onChange={(event) => setNewProfile(event.target.value)} placeholder={t("browser.newProfileName")} aria-label={t("browser.newProfileName")} data-testid="browser-profile-name" />
              <button type="submit">{t("browser.create")}</button>
            </form>}
          <hr />
          <MenuItem disabled={!pageUrl} onClick={() => { close(); window.open(pageUrl!, "_blank"); }}>{t("browser.openExternal")}</MenuItem>
          <MenuItem disabled={agentBusy || !settings || !agent} testId="browser-menu-agent" onClick={() => { close(); startConversation(); }}>{t("browser.newAgentThread")}</MenuItem>
        </div>}</PopMenu>
      </div>
      {!pageUrl && !state?.loading && (
        <div className="browser-start" data-testid="browser-start">
          {settings?.presets.length ? <ul>{settings.presets.map((preset) => (
            <li key={`${preset.profileId} ${preset.url}`}><button type="button" className="ghost" onClick={() => void open(preset.url, preset.profileId)} data-testid="browser-start-favorite">{favorite(preset)}</button></li>
          ))}</ul> : <p className="muted"><T k="browser.startHint" values={{ example: <code>localhost:5173</code> }} /></p>}
        </div>
      )}
      {/* 이 대화가 브라우저를 조작할 때와 조작할 수 있는 대화를 만들 때만 보인다. 페이지만 보는 사람에게는 필요 없다. */}
      {(matchingAgent || agent?.phase === "unavailable" || !pageUrl) && <div className="browser-agent" aria-busy={agentBusy}>
        <div className="browser-toolbar">
          <span className="browser-agent-status" role="status" data-testid="browser-agent-status">{agentLabel}</span>
          {canPause && <button type="button" disabled={agentBusy} onClick={() => void agentAction(() => bridge.agent.pause())} data-testid="browser-agent-pause">{t("browser.pause")}</button>}
          {canResume
            ? <button type="button" disabled={agentBusy} onClick={() => void agentAction(() => bridge.agent.resume())} data-testid="browser-agent-resume">{t("browser.resume")}</button>
            : !canPause && <button type="button" disabled={agentBusy || !settings || !agent} onClick={startConversation} data-testid="browser-agent-new">{t("browser.newAgentThread")}</button>}
        </div>
        {(matchingAgent || agent?.phase === "unavailable") && (agent?.reason || agent?.lastAction) && <div className="browser-message browser-agent-detail">
          {agent.reason && <div>{agent.reason}</div>}
          {agent.lastAction && <div>{t("browser.lastAction", { action: agent.lastAction })}</div>}
        </div>}
      </div>}
      {state?.error && (
        <div className="browser-toolbar" data-testid="browser-failure">
          <span className="error" role="alert" title={state.error.code}>{openFailure(state.error)}</span>
          <button type="button" onClick={() => command("reload")} data-testid="browser-retry">{t("common.retry")}</button>
        </div>
      )}
      {message && (
        <div className="error browser-message" data-testid="browser-message">
          {message}
        </div>
      )}
      <div className="browser-slot" ref={slotRef} data-testid="browser-slot" data-active-profile={state?.profileId ?? ""} title={state?.title ?? ""} />
    </aside>
  );
}
