import { useCallback, useEffect, useRef, useState } from "react";
import { newerDelegatedChatSettings, type DelegatedChatSettingsBridge, type DelegatedChatSettingsState } from "../../shared/delegatedChatSettings";

export function useDelegatedChatSettings(bridge: DelegatedChatSettingsBridge = window.akra.delegatedChat) {
  const [state, setState] = useState<DelegatedChatSettingsState | null>(null);
  const [changing, setChanging] = useState(false);
  const [error, setError] = useState("");
  const request = useRef(0);
  const current = useRef(true);
  const accept = useCallback((value: DelegatedChatSettingsState) => {
    if (current.current) setState(previous => newerDelegatedChatSettings(previous, value));
  }, []);
  useEffect(() => {
    current.current = true;
    const unsubscribe = bridge.onChanged(accept);
    void bridge.state().then(accept, () => {
      if (current.current) setError("위임 설정을 읽을 수 없습니다. 설정을 닫고 다시 여세요.");
    });
    return () => { current.current = false; unsubscribe(); };
  }, [bridge, accept]);
  const setEnabled = useCallback(async (enabled: boolean) => {
    const id = ++request.current;
    setChanging(true);
    setError("");
    try { accept(await bridge.setEnabled(enabled)); }
    catch {
      if (current.current && request.current === id) {
        setError("설정을 변경하지 못했습니다. 현재 상태를 확인한 뒤 다시 시도하세요.");
      }
    } finally {
      if (current.current && request.current === id) setChanging(false);
    }
  }, [bridge, accept]);
  return { state, changing, error, setEnabled };
}

export function delegatedChatSettingsText(state: DelegatedChatSettingsState | null): string {
  if (!state) return "설정 확인 중…";
  switch (state.reason) {
    case "restricted_environment": return "이 실행 환경에서는 위임을 켤 수 없습니다. 일반 Desktop 창에서 다시 시도하세요.";
    case "tunnel_missing": return "Tunnel 설치 파일이 없습니다. 설치 후 다시 켜세요.";
    case "tunnel_invalid": return "Tunnel 설치를 확인해야 합니다. Launcher에서 설치를 복구한 뒤 다시 켜세요.";
    case "starting": return "위임을 켜는 중…";
    case "stopping": return "새 위임을 차단했습니다. 실행기를 닫는 중…";
    case "start_failed": return "위임 실행기를 시작하지 못했습니다. Tunnel과 Gateway 상태를 확인하세요.";
    case "stop_failed": return "위임 실행기를 완전히 닫지 못했습니다. 새 전송은 차단되어 있습니다. 앱을 종료한 뒤 다시 여세요.";
    case "settings_unreadable": return "저장된 설정을 읽지 못해 위임을 껐습니다. 선택을 다시 저장하세요.";
    case "settings_save_failed": return "설정을 저장하지 못했습니다. 이번 실행에서는 꺼져 있습니다. 앱을 다시 열기 전에 끄기를 다시 저장하세요.";
    case "disabled": return "꺼짐 · 새 위임을 보내지 않습니다.";
    default: return state.active ? "켜짐 · 위임할 작업은 직접 선택합니다." : "꺼짐";
  }
}
