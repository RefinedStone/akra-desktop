import { writeFileSync } from "node:fs";
import { join } from "node:path";

const stages = new Set([
  "attach", "open", "older_models", "legacy_row", "legacy_selection", "model_row",
  "effort", "selection_check", "legacy_high", "close", "composer_focus",
]);

// The detached Web Host has no stderr. Keep just the last failure and no page or conversation data.
export function recordPickerFailure(desktopData: string, stage: string, reason: string): void {
  if (!stages.has(stage) || (reason !== "model_unavailable" && reason !== "model_unconfirmed")) return;
  try {
    writeFileSync(join(desktopData, "picker-failure.json"),
      JSON.stringify({ at: new Date().toISOString(), stage, reason }) + "\n", { mode: 0o600 });
  } catch {
    // A read-only profile must not change the delivery outcome.
  }
}
