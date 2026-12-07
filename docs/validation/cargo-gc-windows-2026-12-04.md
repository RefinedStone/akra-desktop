# Local cargo-gc experiment (Windows, #3123)

Decision: **do not enable cargo-gc by default; defer adoption**. The representative
Akra crate passed the space target but missed the no-change build latency target.
Returning to the previous lockfile also rebuilt units that plain Cargo retained.
This is an experiment on one workspace member, not a whole-product capacity claim.

## Reproduction and boundaries

- Akra source: `5dd6bd49a84e7f5c5a651e3237bd0c992a0d332d`.
- Windows x64, Ryzen 9 7900X3D, 64 GB RAM; Cargo 1.95.0, dev/test profiles from
  the repository. Other work was running on the host, so the small timing sample
  is exploratory rather than an idle-host benchmark.
- cargo-gc v0.2, upstream commit
  [d3333f7](https://github.com/leostera/cargo-gc/tree/d3333f7cac802990fdf9ba72677e51ec7414689a);
  built using its locked dependencies in a separate tool target directory.
- Two newly created local target/build directories A and B in a disposable Akra
  worktree. Checked `cargo metadata --no-deps` resolved both directories to the
  respective fresh paths. No active worktree target, shared cache, CI cache or
  global Cargo alias was modified. No `--unused`, size cap or reduced retention.
- A ran Cargo directly; B ran the pinned cargo-gc binary with the same pinned
  Cargo executable. Each used `--locked --offline -p akra-verification`,
  the existing incremental dev/test profiles, and identical source/lockfile.
  The lane order alternated between stages. Timings include wrapper overhead,
  excluding disk-size enumeration. The Cargo output's `Compiling` lines count
  compiled units, not distinct package names.
- Sequence: cold build, three no-change builds, test --no-run, add one public
  function to the member's lib.rs (build and test --no-run), restore the source
  (build), update serde_json 1.0.149 to 1.0.154 (build and test --no-run),
  restore the original Cargo.lock (build and test --no-run), run tests.
  Both source and lockfile were restored byte-for-byte; the worktree was clean.
- Size is the sum of regular file lengths, not NTFS allocated bytes. Peak is the
  maximum after completed commands, not instantaneous peak during compilation.
  Dry-run before the second B build left the measured target size unchanged.
  A separate dry-run after changing the lockfile identified six stale units and
  two incremental caches (68.8 MiB) in the dedicated B directory. The lockfile
  was then restored. No actual deletion outside B was requested.

## Measurements

| Stage | A Cargo (ms) | B cargo-gc (ms) | A MiB | B MiB |
| --- | ---: | ---: | ---: | ---: |
| Cold build | 5,809 | 5,712 | 144.68 | 144.70 |
| No-change build (median of 3) | 159 | 184 | 144.68 | 144.70 |
| Test --no-run | 1,571 | 1,580 | 175.81 | 175.84 |
| Source edit build | 655 | 782 | 196.00 | 196.02 |
| Source edit test --no-run | 775 | 834 | 218.94 | 218.96 |
| Source revert build | 696 | 694 | 218.78 | 218.80 |
| Dependency update build | 2,528 | 2,791 | 256.30 | 144.71 |
| Dependency update test --no-run | 1,629 | 1,548 | 287.51 | 175.92 |
| Dependency revert build | 168 | 2,607 | 287.51 | 144.70 |
| Revert test --no-run | 803 | 1,533 | 287.24 | 175.84 |
| Actual tests | 717 | 718 | 287.24 | 175.84 |

All 26 lane commands completed successfully; the final tests passed 24/24 in
each lane (no ignored or failed tests). No file-lock errors appeared in the
observed commands. The per-stage raw file-length and compilation-count measurements
are in [cargo-gc-windows-2026-12-04.json](cargo-gc-windows-2026-12-04.json).

| Decision criterion | Observation | Result |
| --- | --- | --- |
| Final size reduction >= 25% | 287.24 -> 175.84 MiB (-38.8%) | Pass |
| No-change build median slowdown <= 10% | 159 -> 184 ms (+15.7%) | Fail |
| Build/test correctness | 26 successful commands, 24 tests per lane | Pass |
| Reverting dependency | 168 -> 2,607 ms; 0 -> 3 compiling units | Significant trade-off |

End-of-command peak: 287.51 MiB vs 218.96 MiB. The final size reduction is
mostly stale dependency units and incremental caches. The two lockfile
transitions collected 111.8 MiB and 68.9 MiB according to cargo-gc. With the
same lockfile, the measured early builds gained essentially no space benefit.

## Policy

Keep plain Cargo as the default. Do not install a global alias, enable cleanup
on every build, or apply cargo-gc to existing/shared worktree targets, portable
builds, or Sonar coverage targets. The measured member is small; the whole
akra-ade target and long-lived branch switching have not been benchmarked.
A future adoption experiment should use a full, isolated Akra workspace and
representative longer history, repeat on an idle host, and record separately
the costs of returning to a prior dependency lock. Keep the existing target
cleanup and cache policies unchanged until that evidence passes the thresholds.
