export type DelegatedChatSettingsReason =
  | "disabled"
  | "restricted_environment"
  | "tunnel_missing"
  | "tunnel_invalid"
  | "starting"
  | "stopping"
  | "start_failed"
  | "stop_failed"
  | "settings_unreadable"
  | "settings_save_failed"
  | null;

/** 사용자의 저장된 선택과 이 실행에서 실제로 연결된 위임 구동기를 구분한다. */
export interface DelegatedChatSettingsState {
  enabled: boolean;
  active: boolean;
  reason: DelegatedChatSettingsReason;
  revision: number;
}

export interface DelegatedChatSettingsBridge {
  state(): Promise<DelegatedChatSettingsState>;
  setEnabled(enabled: boolean): Promise<DelegatedChatSettingsState>;
  onChanged(listener: (state: DelegatedChatSettingsState) => void): () => void;
}

/** 다른 창의 변경 이벤트보다 늦게 도착한 조회·설정 응답은 적용하지 않는다. */
export function newerDelegatedChatSettings(
  current: DelegatedChatSettingsState | null,
  incoming: DelegatedChatSettingsState,
): DelegatedChatSettingsState {
  return current && current.revision > incoming.revision ? current : incoming;
}
