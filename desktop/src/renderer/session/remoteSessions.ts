/** Reconcile only the affected hosts. In-flight requests on other hosts must survive settings changes. */
export function reconcileRemoteSessions<T>(
  sessions: Map<string, T>,
  hosts: readonly string[],
  writeHosts: readonly string[],
  create: (host: string, writable: boolean) => T,
  update: (session: T, writable: boolean, host: string) => void,
  close: (host: string, session: T) => void,
): void {
  const desired = new Set(hosts);
  for (const [host, session] of sessions) {
    if (!desired.has(host)) {
      close(host, session);
      sessions.delete(host);
    }
  }
  for (const host of desired) {
    const writable = writeHosts.includes(host);
    const session = sessions.get(host);
    if (session) update(session, writable, host);
    else sessions.set(host, create(host, writable));
  }
}
