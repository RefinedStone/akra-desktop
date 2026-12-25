// 화면 오른쪽의 브라우저 패널이다 (R3). 주소 줄과 메뉴(즐겨찾기, 프로필)는 여기서 그리고, 페이지는 main 의
// WebContentsView 가 아래 빈 자리 위에 그린다. 그래서 이 자리의 위치와 크기를 바뀔 때마다 main 에 알린다.
import { type FormEvent, useEffect, useLayoutEffect, useRef, useState } from "react";

import type { BrowserBridge, BrowserPreset, BrowserSettings, BrowserState } from "../../shared/bridge";
import type { BrowserAgentState } from "../../shared/browserAgent";
import { MenuItem, PopMenu } from "../design/PopMenu";
import { profileIdFromName } from "./profileId";
import { AgentArmedMark } from "../agentUi/AgentArmedMark";
import { AgentFillMark } from "../agentUi/AgentFillMark";
import { useArmedAction } from "../agentUi/invoke";
import { useViewingLocation } from "../conversation/viewingLocation";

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
  const agentLabel = !agent ? "브라우저 연결 확인 중" : !matchingAgent && agent.phase !== "unavailable"
    ? "지금은 사람만 이 브라우저를 씁니다."
    : ({ idle: "사람이 조작 중", active: "에이전트 제어", paused: "일시 정지", handoff: "사용자 입력 대기", unavailable: "브라우저 제어 사용 불가" } as const)[agent.phase];

  const bounds = () => {
    const rect = slotRef.current?.getBoundingClientRect();
    return rect ? { x: rect.left, y: rect.top, width: rect.width, height: rect.height } : { x: 0, y: 0, width: 0, height: 0 };
  };

  useEffect(() => {
    void bridge.loadSettings().then((loaded) => {
      setSettings(loaded);
      setProfileId(loaded.profiles[0]?.id ?? "default");
    });
    const unsubscribe = bridge.onState((next) => {
      if ("settingsChanged" in next) {
        void bridge.loadSettings().then((loaded) => {
          setSettings(loaded);
          setProfileId((current) => loaded.profiles.some((profile) => profile.id === current) ? current : loaded.profiles[0]!.id);
        });
        return;
      }
      setState(next);
      if (next.error) setMessage(`페이지를 열 수 없습니다: ${next.error}`);
    });
    return () => {
      unsubscribe();
      bridge.hide();
    };
  }, [bridge]);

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
    if (!(await bridge.navigate(url))) setMessage("http(s) 주소만 열 수 있습니다.");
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
      setMessage(`저장하지 못했습니다: ${error instanceof Error ? error.message : String(error)}`);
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
      setMessage(`지우지 못했습니다: ${error instanceof Error ? error.message : String(error)}`);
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
        {profileId !== settings?.profiles[0]?.id && <span className="chip" title="이 프로필의 쿠키와 로그인을 씁니다" data-testid="browser-profile">{profileName(profileId)}</span>}
      {/* 주소 칸은 입력만으로 이동하지 않는다. 이동은 "이동"(Enter)이라 commit 이다 (plan 36 §5.3). 뒤로·앞으로·새로 고침·프리셋·프로필은 바로 적용되므로 붙이지 않는다. */}
      <form className="browser-go" onSubmit={submitAddress} data-agent-surface="browser" data-agent-target={profileId}>
        <button type="button" onClick={() => bridge.command("back")} disabled={!state?.canGoBack} aria-label="뒤로">
          ←
        </button>
        <button type="button" onClick={() => bridge.command("forward")} disabled={!state?.canGoForward} aria-label="앞으로">
          →
        </button>
        <button type="button" onClick={() => bridge.command(state?.loading ? "stop" : "reload")} aria-label={state?.loading ? "멈춤" : "새로 고침"}>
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
          placeholder="주소 (예: qa.example.com)"
          aria-label="주소"
          data-testid="browser-address"
          data-agent-field="address"
          data-agent-redact="url"
        />
        <AgentFillMark name="browser/address" />
        <button type="submit" ref={goRef} className={goArmed ? "agent-armed" : undefined} data-agent-action="go" data-agent-class="commit" data-testid="browser-go">이동</button>
        <AgentArmedMark name="browser/go" />
      </form>
        <button type="button" onClick={toggleFavorite} disabled={!pageUrl} aria-pressed={isFavorite} aria-label="즐겨찾기" title={isFavorite ? "즐겨찾기에서 빼기" : "즐겨찾기에 넣기"} data-testid="browser-favorite">{isFavorite ? "★" : "☆"}</button>
        <PopMenu name="브라우저 메뉴" icon="more" testId="browser-menu">{(close) => <div className="browser-menu">
          <h4>즐겨찾기</h4>
          {settings?.presets.length === 0 && <p className="muted">☆ 를 누르면 지금 페이지가 여기에 남습니다.</p>}
          {settings?.presets.map((preset) => (
            <div key={`${preset.profileId} ${preset.url}`} className="browser-menu-row">
              <MenuItem testId="browser-menu-favorite" onClick={() => { close(); void open(preset.url, preset.profileId); }}>{favorite(preset)}</MenuItem>
              <button type="button" aria-label={`${preset.name} 즐겨찾기에서 빼기`} title="즐겨찾기에서 빼기" data-testid="browser-favorite-remove"
                onClick={() => void save((saved) => ({ ...saved, presets: saved.presets.filter((other) => other.url !== preset.url || other.profileId !== preset.profileId) }))}>×</button>
            </div>
          ))}
          <hr />
          <h4>프로필 · 쿠키와 로그인이 따로 있습니다</h4>
          {settings?.profiles.map((profile) => removing === profile.id ? (
            <div key={profile.id} className="browser-menu-row" role="group" aria-label={`${profile.name} 프로필 지우기`}>
              <p>{profile.name}: 로그인과 즐겨찾기도 지웁니다.</p>
              <button type="button" autoFocus onClick={() => void removeProfile(profile.id)} data-testid="browser-profile-remove-confirm">지우기</button>
              <button type="button" onClick={() => setRemoving(null)}>취소</button>
            </div>
          ) : (
            <div key={profile.id} className="browser-menu-row">
              <MenuItem on={profile.id === profileId} testId="browser-menu-profile" onClick={() => { close(); setProfileId(profile.id); }}>{profile.name}</MenuItem>
              {severalProfiles && <button type="button" aria-label={`${profile.name} 프로필 지우기`} title="프로필 지우기" onClick={() => setRemoving(profile.id)} data-testid="browser-profile-remove">×</button>}
            </div>
          ))}
          {newProfile === null
            ? <MenuItem icon="plus" testId="browser-add-profile" onClick={() => setNewProfile("")}>새 프로필</MenuItem>
            : <form className="browser-menu-row" onSubmit={(event) => { event.preventDefault(); const name = newProfile.trim(); setNewProfile(null); if (name) { close(); void addProfile(name); } }}>
              <input autoFocus value={newProfile} maxLength={MAX_NAME} onChange={(event) => setNewProfile(event.target.value)} placeholder="새 프로필 이름" aria-label="새 프로필 이름" data-testid="browser-profile-name" />
              <button type="submit">만들기</button>
            </form>}
          <hr />
          <MenuItem disabled={!pageUrl} onClick={() => { close(); window.open(pageUrl!, "_blank"); }}>기본 브라우저에서 열기</MenuItem>
          <MenuItem disabled={agentBusy || !settings || !agent} testId="browser-menu-agent" onClick={() => { close(); startConversation(); }}>AI 가 조작하는 새 대화</MenuItem>
        </div>}</PopMenu>
      </div>
      {!pageUrl && !state?.loading && (
        <div className="browser-start" data-testid="browser-start">
          {settings?.presets.length ? <ul>{settings.presets.map((preset) => (
            <li key={`${preset.profileId} ${preset.url}`}><button type="button" className="ghost" onClick={() => void open(preset.url, preset.profileId)} data-testid="browser-start-favorite">{favorite(preset)}</button></li>
          ))}</ul> : <p className="muted">주소를 넣으면 페이지가 여기에 열립니다. <code>localhost:5173</code> 도 됩니다.</p>}
        </div>
      )}
      {/* 이 대화가 브라우저를 조작할 때와 조작할 수 있는 대화를 만들 때만 보인다. 페이지만 보는 사람에게는 필요 없다. */}
      {(matchingAgent || agent?.phase === "unavailable" || !pageUrl) && <div className="browser-agent" aria-busy={agentBusy}>
        <div className="browser-toolbar">
          <span className="browser-agent-status" role="status" data-testid="browser-agent-status">{agentLabel}</span>
          {canPause && <button type="button" disabled={agentBusy} onClick={() => void agentAction(() => bridge.agent.pause())} data-testid="browser-agent-pause">일시 정지</button>}
          {canResume
            ? <button type="button" disabled={agentBusy} onClick={() => void agentAction(() => bridge.agent.resume())} data-testid="browser-agent-resume">제어 재개</button>
            : !canPause && <button type="button" disabled={agentBusy || !settings || !agent} onClick={startConversation} data-testid="browser-agent-new">AI 가 조작하는 새 대화</button>}
        </div>
        {(matchingAgent || agent?.phase === "unavailable") && (agent?.reason || agent?.lastAction) && <div className="browser-message browser-agent-detail">
          {agent.reason && <div>{agent.reason}</div>}
          {agent.lastAction && <div>마지막 동작: {agent.lastAction}</div>}
        </div>}
      </div>}
      {message && (
        <div className="error browser-message" data-testid="browser-message">
          {message}
        </div>
      )}
      <div className="browser-slot" ref={slotRef} data-testid="browser-slot" data-active-profile={state?.profileId ?? ""} title={state?.title ?? ""} />
    </aside>
  );
}
