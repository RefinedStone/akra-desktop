import { useCallback, useEffect, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import {
  operationPending, type LegacyAvailability, type ProviderConnectionBridge, type ProviderCredentialState,
} from "../../shared/providerCredentials";
import { ProviderGatewayError } from "./providerGateway";

export function providerConnectionKey(state: ProviderCredentialState | null): string {
  const reference = state?.activeConnection?.reference;
  return reference ? [reference.profileId, reference.provider, reference.connectionId, reference.revision].join(":") : "";
}
export function useProviderConnection(bridge: ProviderConnectionBridge) {
  const [state, setState] = useState<ProviderCredentialState | null>(null);
  const [legacy, setLegacy] = useState<LegacyAvailability>({ kind: "absent" });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Kept apart from the error of an action: the next successful read clears only this one.
  const [loadError, setLoadError] = useState<string | null>(null);
  const alive = useRef(false);
  const loadSequence = useRef(0);
  const actionSequence = useRef(0);
  const message = (cause: unknown) => cause instanceof ProviderGatewayError ? cause.message : t("work.connectionStateUnknown");

  const reload = useCallback(async () => {
    const sequence = ++loadSequence.current;
    try {
      const current = await bridge.status();
      if (!alive.current || sequence !== loadSequence.current) return;
      setState(current); setLoadError(null);
      const available = await bridge.legacyStatus();
      if (alive.current && sequence === loadSequence.current) setLegacy(available);
    } catch (cause) {
      if (alive.current && sequence === loadSequence.current) setLoadError(message(cause));
    }
  }, [bridge]);

  useEffect(() => {
    alive.current = true;
    setState(null); setError(null); setLoadError(null); setBusy(false); setLegacy({ kind: "absent" });
    const unsubscribe = bridge.onChanged(changed => {
      if (changed) { setState(null); loadSequence.current++; }
      void reload();
    });
    void reload();
    return () => { alive.current = false; loadSequence.current++; actionSequence.current++; unsubscribe(); };
  }, [bridge, reload]);

  const run = useCallback(async (action: () => Promise<ProviderCredentialState>): Promise<boolean> => {
    const sequence = ++actionSequence.current;
    setBusy(true); setError(null); setLoadError(null);
    try {
      const current = await action();
      if (!alive.current || sequence !== actionSequence.current) return false;
      const read = ++loadSequence.current;
      const newest = () => alive.current && sequence === actionSequence.current && read === loadSequence.current;
      setState(current); setLoadError(null);
      // The action is done. A failed read after it is a read error, and the next good read clears it.
      try {
        const available = await bridge.legacyStatus();
        if (newest()) setLegacy(available);
      } catch (cause) {
        if (newest()) setLoadError(message(cause));
      }
      return alive.current && sequence === actionSequence.current;
    } catch (cause) {
      if (!alive.current || sequence !== actionSequence.current) return false;
      setError(message(cause));
      await reload();
      return false;
    } finally {
      if (alive.current && sequence === actionSequence.current) setBusy(false);
    }
  }, [bridge, reload]);

  return {
    state, legacy, busy, error: error ?? loadError, run, reload,
    pending: operationPending(state?.operation ?? null),
    canConnect: state?.capabilities.nativeInput === true && state.capabilities.keyring,
    canCleanLegacy: state?.capabilities.legacyImport === true && state.status === "disconnected" && state.revision > 0 &&
      !state.operation?.cleanupPending && (legacy.kind === "available" || legacy.kind === "unavailable"),
    canMigrate: state?.capabilities.legacyImport === true && state.capabilities.keyring &&
      (legacy.kind === "pending" || (legacy.kind === "available" && state.revision === 0)),
  };
}
