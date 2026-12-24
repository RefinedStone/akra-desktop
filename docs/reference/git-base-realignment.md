# Graph base realignment

Choose the commits to retain with their row checkboxes. Drag the current local branch label onto the new base, or select the new base using the graph arrow keys and open **다른 작업…** (or `Ctrl+G`) and activate **base 다시 맞추기**. Both routes request the same plan; neither changes a ref. The plan shows the original HEAD, target SHA, ancestor-ordered picks, patch-equivalent exclusions, and conflict predictions. A recent forced update of a remote-tracking ref is a hint, not approval.

The default is local only. Confirm **실행** in the plan to back up the original branch, reset with Git's untracked-file protection and replay the selected commits. The repository queue and operation journal cover the group. After a conflict use the group record to continue, skip a pick, or abort; undo after completion requires the recorded final tip. No local plan can grant remote permission.

To add a remote step, activate **원격에도 반영할지 확인** in the same dialog **before confirming the local plan**. Failed or unreviewed protection, an unsupported destination, a missing branch, or an unavailable remote leaves the step out and shows why. When eligible, the plan records the exact origin push URL, branch and fetched SHA. After local success, use **원격에도 반영…** in the group record for a separate native confirmation. Policy or remote changes refuse publication. Retrying that step never replays the local reset or picks. An already-matching remote tip is reported without another write. Undo changes local refs only; it never rewrites a remote.

Every drag has a keyboard route that requests the same plan:

| Drag | Keyboard |
| --- | --- |
| Current local branch label onto a commit row | Arrow keys select the row, then **다른 작업…** and **base 다시 맞추기** |

The scenario test `realign_graph_screen` covers the whole flow with real Electron, real Git and a disposable bare `origin`: forced-update hint, protected destination left out with its reason, drag and keyboard preview, local grouped replay, SHA-lease publication and local-only undo. The test answers the operator's native confirmations itself. Build Desktop first (`cd desktop && npm ci && node node_modules/electron/install.js && npm run build`), then run `cargo test --locked --lib realign_graph_screen -- --ignored`.
