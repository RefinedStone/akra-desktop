import { useCallback, useEffect, useRef, useState } from "react";
import { newerDelegatedChatSettings, type DelegatedChatSettingsBridge, type DelegatedChatSettingsState } from "../../shared/delegatedChatSettings";
import { t } from "../../shared/i18n";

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
      if (current.current) setError(t("views.delegationReadFailed"));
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
        setError(t("views.delegationChangeFailed"));
      }
    } finally {
      if (current.current && request.current === id) setChanging(false);
    }
  }, [bridge, accept]);
  return { state, changing, error, setEnabled };
}

export function delegatedChatSettingsText(state: DelegatedChatSettingsState | null): string {
  if (!state) return t("views.delegationChecking");
  switch (state.reason) {
    case "restricted_environment": return t("views.delegationRestricted");
    case "starting": return t("views.delegationStarting");
    case "stopping": return t("views.delegationStopping");
    case "start_failed": return t("views.delegationStartFailed");
    case "stop_failed": return t("views.delegationStopFailed");
    case "settings_unreadable": return t("views.delegationUnreadable");
    case "settings_save_failed": return t("views.delegationSaveFailed");
    case "disabled": return t("views.delegationOff");
    default: return state.active ? t("views.delegationOn") : t("common.off");
  }
}
