import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Workspace } from "../Workspace";

export function InConversation(props: VariantProps) {
  return <Workspace {...props} decideIn="talk" />;
}
