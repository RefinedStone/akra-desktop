export type TurnContextScope = Readonly<{ threadId: string; taskId?: string; paths: readonly string[] }>;
export type TurnContextApproval = Readonly<{ threadId: string; proposalId: string }>;
export type TurnContextProposal = Readonly<{
  proposalId: string | null;
  items: readonly Readonly<{ kind: string; key: string; observedVersion: string }>[];
}>;

export function parseTurnContextProposal(value: unknown): TurnContextProposal {
  const result = value as Partial<TurnContextProposal> | null;
  if (!result || !Array.isArray(result.items) || result.items.length > 3
      || (result.items.length === 0 ? result.proposalId !== null
        : typeof result.proposalId !== "string" || !/^[0-9a-f]{32}$/u.test(result.proposalId))
      || !result.items.every(item => item && typeof item.kind === "string"
        && typeof item.key === "string" && typeof item.observedVersion === "string")) {
    throw new Error("자료 제안을 확인하지 못했습니다.");
  }
  return result as TurnContextProposal;
}
