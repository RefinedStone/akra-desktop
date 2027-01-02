# Sonar push Clippy: keep restores, do not add a writer (#3655 / #3091)

**Decision, 2026-12-17 UTC: KEEP restore-only; ADJUST the diagnosis.**
The registry works. A dev build snapshot is not a lint snapshot. The existing
prerelease warmer supplied a real fallback once, but a hit removed much more
compiler chatter than runner time. Nothing here enables a new job or save,
changes lint scope or weakens the gate.

## A real hit and miss across the repository rename

Both successful dev pushes used the same Cargo inputs, Rust source, Clippy
command, rustc 1.95.0, Ubuntu 26.04 image `20261122.9.1` and registry key.
The [diff](https://github.com/RefinedStone/akra-desktop/compare/f111bbd80b71210238dd93bf2d5461f6b73b6f5a...2b7b958636edac7e1f597ba3a22c9a594d837c35)
changes workflow, script and documentation files. The absolute target path
changed with the repository name. It is part of the [cache boundary](../../scripts/ci-cache.mjs),
so the old prefix cannot match even when the Rust source is identical.

| Dec 2 dev push (attempt 1) | Target | Restore | Clippy + seal | Clippy job | Scan job | Total runner time | Cargo Compiling lines |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [f111bbd8](https://github.com/RefinedStone/akra-desktop/actions/runs/46845658768/job/143337150843) | fallback `cf9d312ce6714145ad24dbae` | 4 s | 137 s | 164 s | 362 s | 526 s | 0 |
| [2b7b9586](https://github.com/RefinedStone/akra-desktop/actions/runs/46861587374/job/143392001268) | miss `ec5ab618be69916bed57c445` | 0 s | 158 s | 178 s | 333 s | 511 s | 100 |

The [prerelease producer](https://github.com/RefinedStone/akra-desktop/actions/runs/46834560281/job/143299687583)
saved the lint key ending in `86dfd2064f899cf99485a27f229ec0c62ad1c6c1`.
The dev consumer logged that exact key and 159,875,896 bytes restored. This
was a fallback, not a same-SHA exact hit. The Clippy job was 14 s shorter,
but combined occupancy was 15 s higher. One pair on different runners and
revisions is not a controlled speedup estimate. Log-line counts are not units
of work. Restore and Clippy + seal are steps **inside** the Clippy job.

## Why recent dev pushes missed

Three consecutive completed dev pushes (Dec 16 UTC, attempt
1) all restored the registry, missed the lint target and logged 87 Compiling
lines each. The corresponding Dev Rust jobs all restored a previous build
snapshot. The totals sum non-skipped job durations, not elapsed gate latency,
billed minutes, or Sonar server compute.

| Sonar Clippy job | Clippy | Scan | Dev After-Merge, same SHA |
| --- | ---: | ---: | ---: |
| [749beaf8](https://github.com/RefinedStone/akra-desktop/actions/runs/49830780801/job/153537891077) | 150 s | 463 s | [513 s](https://github.com/RefinedStone/akra-desktop/actions/runs/49830780869) |
| [98a6efb4](https://github.com/RefinedStone/akra-desktop/actions/runs/49868313300/job/153671424771) | 203 s | 339 s | [545 s](https://github.com/RefinedStone/akra-desktop/actions/runs/49868313330) |
| [36fa9bdd](https://github.com/RefinedStone/akra-desktop/actions/runs/49877168373/job/153702758337) | 212 s | 454 s | [544 s](https://github.com/RefinedStone/akra-desktop/actions/runs/49877168380) |
| Total | 565 s | 1,256 s | 1,602 s |

- **Same ref, wrong boundary.** For example, [Dev Rust](https://github.com/RefinedStone/akra-desktop/actions/runs/49877168380/job/153703359786)
  and Sonar share rustc 1.95.0, manifest hash `b9039f31…` and build environment
  hash `82c3201639460f6b9ab7bccb`. But `dev-rust/default/target/dev` hashes to
  `dd4386abd31c4c47fce5576c`, not `rust-lint/all/target`'s
  `339724056a325d228a1d34da`. Do not widen the fallback.
- **Default ref, different inputs.** [GitHub cache scope](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching#restrictions-for-accessing-a-cache)
  permits fallback to the default branch, here `prerelease`. On Dec 9
  [the warmer](https://github.com/RefinedStone/akra-desktop/actions/runs/48204616952/job/147965237329)
  saved `rust-lint/all` at 01:28:02 UTC. [Same-push Sonar](https://github.com/RefinedStone/akra-desktop/actions/runs/48204616953/job/147965237528)
  had already missed at 01:25:08. Even if retained, that entry's manifest
  `d88e03a0…` and fingerprint `2a99e242a615e7bc54d2d91d` differ from Dec 16.
  Native lint enforces `-D warnings`; Sonar emits JSON without that denial.
  Reusing compiled inputs never authorizes reusing the report.
- **Storage pressure, not a proven eviction cause.** An earlier Dec 17 UTC
  inventory (exact collection time not recorded) totaled 11,368,588,104 bytes,
  including 14 dev Rust targets (11,229,541,624 bytes) and no Linux X64
  rust-lint key. It exceeded the **local** 10 GiB minus 512 MiB reserve used
  by [coverage admission](../../scripts/sonar-cache-admission.mjs) by
  1,168,040,776 bytes. A fresh snapshot at **2026-12-17 02:23:58–59 UTC** used
  the paginated repository `actions/caches?per_page=100` API without ref or
  key filters. Summing all entries across refs gave 10,821,352,493 bytes,
  matching the usage endpoint's byte total. Within that listing,
  `refs/heads/dev` keys starting with `akra-target-v2-Linux-X64-dev-rust-`
  accounted for 13 targets (10,434,317,037 bytes); no key on any listed ref
  started with `akra-target-v2-Linux-X64-rust-lint-`. The new total was still
  620,805,165 bytes above the local admission threshold. These snapshots do
  not establish an account quota, a billing charge, or an eviction cause.
  #3116 is separate. No cache was deleted.

## Failure isolation and the next check

- [07448b9e](https://github.com/RefinedStone/akra-desktop/actions/runs/49614199772):
  Clippy + seal failed. The advisory scan skipped report download and
  verification and still submitted successfully. [After-Merge](https://github.com/RefinedStone/akra-desktop/actions/runs/49614199671)
  also failed, so this sample does not prove a green gate.
- [69cfc1db](https://github.com/RefinedStone/akra-desktop/actions/runs/49818396116):
  the scan was cancelled; [After-Merge](https://github.com/RefinedStone/akra-desktop/actions/runs/49818396064)
  and its [Confirm Main](https://github.com/RefinedStone/akra-desktop/actions/runs/49818863193)
  succeeded. Confirm Main was a `workflow_run` with prerelease as its
  workflow head. The [publish job, attempt 1](https://github.com/RefinedStone/akra-desktop/actions/runs/49818863193/job/153495455505)
  links it to the dev push with `RUN_ID=49818396064` and records both
  `sourceSha` and `mainSha` as `69cfc1dbb9a7fb4bdd1e1f19025160c7d9ab357d`.
  The published input was the confirmed dev SHA, not the prerelease head.
- On the next ordinary prerelease push, compare the warm job's saved key
  and time with **later** dev restore logs. Compare attempt-specific job
  times and input hashes, not the workflow badge. No manual run is needed.
  Keep the merged-code, no-OIDC producer and verify report run, attempt,
  SHA, tree, flags, toolchain, scope and digest on every scan.
- If repeated matched pairs show a net gain and storage headroom is proven,
  consider a separate protected-push-only dependency snapshot for Sonar,
  with its own prefix, explicit byte cap and refusal on unknown usage.
  Never import PR/fork caches, native targets under a broader key, coverage
  instrumentation or report files. A separate prefix does not reserve space.
  This proposal is not enabled. #3091 still needs equivalent historical
  baselines, live matrix completion, server-side timing and owner cost evidence.

## Recheck without dispatching a workflow

Use the Actions jobs API for attempt 1 and the Clippy job log. To pair
Sonar and After-Merge from the same dev push, compare their full push head
SHAs. For Confirm Main, use the publish job's `RUN_ID` to identify that
After-Merge run, and compare `sourceSha` and `mainSha` with the dev SHA
instead of comparing the Confirm Main workflow head.

Subtract job start from completion, skip jobs marked skipped, and look for
the actual restored key or explicit miss, not just the exit status of the
cache action. For a fresh inventory, paginate the repository caches API and
record the UTC capture time, query filters, ref, key and byte count. A later
listing cannot reconstruct eviction order.

Local Windows fixtures at `36fa9bdd` covered key separation, restore outcomes,
save eligibility, report validation and scanner fallback conditions:

```bash
node --test scripts/ci-cache.test.mjs scripts/sonar-quality.test.mjs scripts/sonar-report.test.mjs scripts/sonar-import.test.mjs scripts/sonar-observation.test.mjs
```

86 passed, 0 failed, 8 Linux-only receipt cases skipped. Neither these tests
nor the sampled runs exercise a live external fork.

## Follow-up: cache evidence on ordinary pushes

Three additional successful dev runs reported registry restoration and no
Clippy target match with the same lint prefix. The Clippy job took
[159 s](https://github.com/RefinedStone/akra-desktop/actions/runs/50015321763/job/154174915930),
[183 s](https://github.com/RefinedStone/akra-desktop/actions/runs/50000920582/job/154126748445),
and [235 s](https://github.com/RefinedStone/akra-desktop/actions/runs/49994862993/job/154106962980).
These are miss-only samples, not a new hit/miss comparison. The latest
listed prerelease push with a lint warmer was still the December 9 run
above. A December 17, 12:51 UTC follow-up query found no live Linux X64
lint entry and 11,434,957,224 bytes of total cache use. These are separate
observations and do not identify why a particular entry disappeared.

The Clippy push job now records the registry and target restore outcomes
and keys with the SHA, run ID and attempt in its summary and log. Read
**exact** or **fallback** as observed restores, **error** as a failed
restore action, and **no-match-reported** as no restored key reported by
a successful action. The last case can also include warnings handled by
the cache client; check the full restore log before attributing a miss to
compatibility, ref visibility or eviction. Skipped or ambiguous results
are separate. A cancelled workflow may have no summary.

This step does not write a cache or change Clippy, the sealed report,
advisory scan eligibility, or gates. Compare completion and runner time
through the jobs API as above; the summary isn't speedup or report
provenance evidence. The KEEP restore-only decision still stands. Do not
mark controlled like-for-like runtime acceptance complete based on these
miss-only runs.

## Final verdict, 2026-12-25 UTC: KEEP restore-only

Ordinary pushes supplied the hit/miss comparison. No run was started for it.
The restore summary of 104 successful dev push runs between 2026-12-17 13:39
and 2026-12-25 05:57 UTC reports 62 fallbacks and 42 misses. None reports an
exact hit.

| Sample | Runs | Clippy job, median | Range |
| --- | ---: | ---: | ---: |
| All misses | 42 | 172 s | 118-234 s |
| All fallbacks | 62 | 123 s | 84-242 s |
| Misses from 12-24 06:28 to 12:02 UTC | 15 | 151 s | 118-180 s |
| Fallbacks from 12-24 12:20 to 21:08 UTC | 19 | 114 s | 95-140 s |

**Cause of the misses: the manifest hash in the key.** On 12-24 at 06:24 UTC
`f1c3ffa01` changed the Cargo manifests on dev. Every later dev push missed
([first miss](https://github.com/RefinedStone/akra-desktop/actions/runs/51526844770)).
Promotion #3960 reached `prerelease` at 12:02:07 UTC. Its warmer saved the
matching lint key, 150,372,968 bytes, at 12:05:34 UTC. The next push
[restored that prefix](https://github.com/RefinedStone/akra-desktop/actions/runs/51583764813),
and so did every sampled push after it. Ref visibility, flags, toolchain and
eviction do not explain this sequence.

The last two rows are the closest comparison: the same day, workflow and lint
scope. The fallback median is 37 s lower. Revisions and runners differ, so this
is an observation, not a controlled estimate. The advisory scan job did not get
shorter: its median was 372.5 s after a miss and 387 s after a fallback.

- **KEEP** the restore-only consumer and the existing prerelease warmer. The
  closest observed medians differ by 37 s of advisory runner time. A miss never
  blocks `Dev Gate`.
- **No new writer.** A dev lint snapshot could help only between a manifest
  change and the next promotion. The caches hold 12.3 GB, above the 10 GiB local
  admission budget of this repository (#3116). That budget is not a GitHub quota.
  Another snapshot adds storage pressure and raises the eviction risk for native
  targets. No eviction was observed here.
- The failure and cancellation evidence above still applies. Nothing in the
  workflow, the gates or the lint scope changes.
