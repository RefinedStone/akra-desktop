import type { ReadResult } from "../../shared/akraWork";
import { visibleWork } from "./focusModel";
import { owner } from "./manyProjects";

// Match Gateway progress::same: it accepts slash-equivalent addresses, not
// case/trailing-slash aliases. Do not drop the stored address merely because
// an explicit current workspace may resolve to the same directory on Windows.
const address = (path: string) => path.replace(/\\/g, "/");

/** Keep the current workspace and at most three other distinct visible workspaces.
 * The ledger returns work in creation order; newer work wins within each tier,
 * but active goals have priority over completed ones. The Gateway authorizes
 * each read independently (including the current workspace, even without work). */
export function preparationWorkspaces(snapshot: ReadResult, workspace: string | null): string[] {
  const projects = snapshot.projects;
  if (!projects) return [];
  const selected = workspace ? [workspace] : [];
  const limit = selected.length + 3;
  const seen = new Set(selected.map(address));
  const visible = snapshot.works.toReversed().filter(view => view.work.projectId && view.work.stage !== "stopped" &&
    visibleWork(view, owner(projects, view.work)));
  const active = visible.filter(view => view.work.stage !== "done");
  const completed = visible.filter(view => view.work.stage === "done");
  for (const view of [...active, ...completed]) {
    const folder = view.work.repository?.workspace;
    if (!folder || seen.has(address(folder))) continue;
    seen.add(address(folder));
    selected.push(folder);
    if (selected.length === limit) break;
  }
  return selected;
}
