# PR creation offer: correlation and decision contract (#2819)

This is the first slice of plan 20 §6.1, not a runtime feature flag or a
finished registration workflow. The existing distributor's PR-validation
registration is tied to an immutable delivery queue item; synthesizing that
item for an arbitrary PR would cross the existing authority boundary.

## Rules in this slice

- Correlate a successful, trusted normalized gh pr create command observation
  containing one canonical GitHub PR URL with an independently read open PR,
  creation time inside the command interval, head repository, branch and SHA
  matching the host-observed worktree.
- Do not infer a creation event from a model message, arbitrary output,
  a failed/unknown command, an older PR or a mismatched/forked head.
- Key one process-local offer by normalized repository and PR number.
  A second event or decision cannot issue another registration intent.
- Accept only after a fresh GitHub read and a current, matching worktree/head
  and base branch. An evidence change invalidates the offer; ignore is
  terminal for the particular PR, and pending offers expire.
- Record accepted intent separately from registered/rejected/unknown outcome.
  An unknown outcome never triggers retry in this ledger.
- Initial evidence freshness: 120 seconds. Offer TTL: 600 seconds.
  These are conservative proposed defaults, not user-configurable policy.
  The bounded process-local ledger fails closed at 1024 entries, rather
  than evicting identities and permitting replay.

## Remaining work (keep #2819 open)

1. Map actual app-server command completion and host worktree observations
   into the normalized command contract (reject compound shell commands and
   uncertain argv). Extend GitHub read provenance to supply the full poll
   evidence, including head repository and PR creation time.
2. Implement durable offer/decision/intent journal with restart recovery and
   atomic reservation; establish the retention policy. The current ledger
   guarantees uniqueness only within a single process/owner.
3. Expose a dedicated, authorized PR registration command, bind the accepted
   intent and authoritative result to the journal, and wire Attention UI
   actions. Revalidate at the actual command dispatch boundary. No external
   write or registration is performed by this PR.
4. Run end-to-end replay, restart, multi-client, and command-result tests
   against the wired path before closing the issue.

No real account, model turn, remote mutation, or new approval authority is
needed for the pure contract tests. Forks, noncanonical output and uncertain
timestamps are deliberately rejected until the trusted adapters can prove them.
