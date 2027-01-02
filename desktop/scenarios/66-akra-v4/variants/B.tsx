import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Workspace } from "../Workspace";

export function OnSheet(props: VariantProps) {
  return <Workspace {...props} decideIn="sheet" />;
}
