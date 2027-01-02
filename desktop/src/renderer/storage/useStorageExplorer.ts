import { useCallback, useEffect, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import type { ExtensionCall } from "../extensions/repositoryExtensions";
import { storageErrorText } from "./storageReasons";
import { isActiveJob, scanJobs, type ExtensionJob, type StorageNode, type StorageSnapshot, type StorageVolume } from "./storageTypes";

export function sameSnapshot(value: { snapshot_id: string; revision: number }, snapshot: StorageSnapshot): boolean {
  return value.snapshot_id === snapshot.id && value.revision === snapshot.revision;
}

const LAST_VOLUME_KEY = "akra.storage.volume";
/** 마지막에 분석한 디스크이다. 실패한 작업은 디스크를 말하지 않아서, 기억하지 않으면 첫 디스크의 실패로 보인다. */
function lastVolume(): string | null {
  try { return localStorage.getItem(LAST_VOLUME_KEY); } catch { return null; }
}

export function useStorageExplorer(call: ExtensionCall, epoch: number, scopeKey: string, enabled: boolean) {
  const [volumes, setVolumes] = useState<StorageVolume[] | null>(null);
  const [jobs, setJobs] = useState<ExtensionJob[]>([]);
  const [snapshot, setSnapshot] = useState<StorageSnapshot | null>(null);
  const [root, setRoot] = useState<StorageNode | null>(null);
  const [volumeId, setVolumeId] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(true);
  const restoring = loading && !snapshot;
  const scope = useRef({ key: scopeKey, enabled, epoch: 0 });
  if (scope.current.key !== scopeKey || scope.current.enabled !== enabled) scope.current = { key: scopeKey, enabled, epoch: scope.current.epoch + 1 };
  const currentSnapshot = useRef(snapshot);
  currentSnapshot.current = snapshot;
  const currentJobId = useRef<string | null>(null);
  const refreshSequence = useRef(0);
  const interaction = useRef(0);

  const refresh = useCallback(async () => {
    const life = scope.current, sequence = ++refreshSequence.current;
    if (!enabled) return;
    setLoading(true);
    try {
      const [listed, result] = await Promise.all([
        call<StorageVolume[] | { volumes: StorageVolume[] }>("volumes"),
        call<{ jobs: ExtensionJob[] }>("jobs"),
      ]);
      if (scope.current !== life || sequence !== refreshSequence.current) return;
      const available = Array.isArray(listed) ? listed : listed.volumes;
      setVolumes(available);
      setVolumeId(previous => previous || available.find(item => item.supported && item.id === lastVolume())?.id || available.find(item => item.supported)?.id || "");
      const currentJobs = scanJobs(result.jobs);
      setJobs(currentJobs);
      if (!currentJobs.length) {
        currentJobId.current = null; currentSnapshot.current = null;
        setSnapshot(null); setRoot(null); return;
      }
      const latest = currentJobs[0]!;
      const progress = latest.progress && typeof latest.progress === "object" ? latest.progress as { volume_id?: unknown } : null;
      if (isActiveJob(latest) && typeof progress?.volume_id === "string" && progress.volume_id) setVolumeId(progress.volume_id);
      if (currentJobId.current !== latest.id) {
        currentJobId.current = latest.id; currentSnapshot.current = null; interaction.current++;
        if (latest.result) setVolumeId(latest.result.volume_id);
        setSnapshot(null); setRoot(null);
      }
      if (!latest.result) {
        currentSnapshot.current = null; setSnapshot(null); setRoot(null); return;
      }
      const next = await call<StorageSnapshot | null>("snapshot", { snapshot_id: latest.result.id })
        .catch(error => { if (String(error).includes("snapshot_pending")) return null; throw error; });
      if (scope.current !== life || sequence !== refreshSequence.current || !next) return;
      const old = currentSnapshot.current;
      const changed = old?.id !== next.id || old.revision !== next.revision;
      if (!changed) return;
      const top = await call<StorageNode>("get_node", { snapshot_id: next.id, node_id: next.root_node_id });
      if (scope.current !== life || sequence !== refreshSequence.current || !sameSnapshot(top, next)) return;
      // Bind the initial/restored result once. Later refreshes keep the user's next-scan choice.
      if (old?.id !== next.id) setVolumeId(next.volume_id);
      currentSnapshot.current = next;
      setSnapshot(next); setRoot(top);
    } catch (failure) { if (scope.current === life && sequence === refreshSequence.current) setError(storageErrorText(failure)); }
    finally { if (scope.current === life && sequence === refreshSequence.current) setLoading(false); }
  }, [call, enabled]);

  useEffect(() => {
    setVolumes(null); setVolumeId(""); setJobs([]); setSnapshot(null); currentSnapshot.current = null; currentJobId.current = null; setBusy(false); setLoading(true);
    setRoot(null); setError("");
    interaction.current++;
  }, [scopeKey]);
  useEffect(() => { void refresh(); return () => { refreshSequence.current++; }; }, [refresh, epoch]);
  useEffect(() => () => { scope.current = { ...scope.current, enabled: false, epoch: scope.current.epoch + 1 }; }, []);

  const scan = async () => {
    const life = scope.current;
    if (!enabled || busy || restoring || !volumes?.some(volume => volume.id === volumeId && volume.supported)) return;
    setBusy(true); setError(""); interaction.current++;
    try { localStorage.setItem(LAST_VOLUME_KEY, volumeId); } catch { /* 다음에 첫 디스크를 고른다 */ }
    try {
      await call<ExtensionJob>("scan", { volume_id: volumeId, options: {} }, crypto.randomUUID());
      if (scope.current === life) await refresh();
    } catch (failure) {
      if (scope.current === life) { setError(t("storage.checkIntake", { reason: storageErrorText(failure) })); await refresh(); }
    } finally { if (scope.current === life) setBusy(false); }
  };
  const cancel = async () => {
    const life = scope.current, job = jobs[0];
    if (!job || busy) return;
    setBusy(true); setError("");
    try { await call("cancel", { job_id: job.id }); if (scope.current === life) await refresh(); }
    catch (failure) { if (scope.current === life) setError(storageErrorText(failure)); }
    finally { if (scope.current === life) setBusy(false); }
  };
  return { scope, interaction, volumes, jobs, snapshot, root, volumeId, setVolumeId, error, setError, busy, loading, restoring, scan, cancel, refresh, currentSnapshot };
}
