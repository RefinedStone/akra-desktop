import { Slot } from "../slots";
import StoragePanel from "../storage/StoragePanel";
import type { RegisteredPanelProps } from "./registry";
export default function StorageRegisteredPanel(props: RegisteredPanelProps) {
  return <Slot name="storage-panel"><StoragePanel {...props} /></Slot>;
}
