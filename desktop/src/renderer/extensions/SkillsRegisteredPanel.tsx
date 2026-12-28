import { SkillsPanel } from "../skills/SkillsPanel";
import { Slot } from "../slots";
import type { RegisteredPanelProps } from "./registry";
export default function SkillsRegisteredPanel({ skills }: RegisteredPanelProps) {
  return <Slot name="skills-panel"><SkillsPanel {...skills} /></Slot>;
}
