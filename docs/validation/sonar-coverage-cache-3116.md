# Sonar Rust coverage cache: measurement (#3116)

Measured 2026-12-08 on `dev` with `sonar-coverage.yml` (`suite=rust`), Linux `ubuntu26`
(`20261129.15.1`), Rust 1.95.0, cargo-llvm-cov 0.9.2. The cache implementation is #3259 and #3287.
Baseline from the issue: "Instrument Linux workspace once" took about 1050 s without a cache.

## Runs

| Run | `rust_cache` | Source | Restore (registry / target) | Instrument | Result |
| --- | --- | --- | --- | --- | --- |
| 48032358155 | false | `2619ec5c9` | disabled / disabled | 1078 s | success, sealed |
| 48038085765 | true | `2619ec5c9` | miss / miss | 1183 s | failure: flaky `admin_binary_reports_actual_ephemeral_port_and_exits_on_interrupt` (Broken pipe), fixed by #3316 |
| 48044150373 | true | `f6bdc0446` | miss / miss | 1170 s | success, sealed; save refused by admission |
| 48050334616 | true | `f0e61aff1` | — | — | cancelled by a duplicate dispatch (same concurrency group) |
| 48052485651 | true | `f0e61aff1` | miss / miss | 1073 s | failure: `llvm-profdata merge` rejected one `*.profraw` ("file header is corrupt") |

All runs compiled 357 units with 0 fresh units: no run started from a warm target.

## Cache sizes and admission (run 48044150373)

| Entry | Bytes | Cap | Eligible |
| --- | --- | --- | --- |
| registry | 256,936,318 (245 MiB) | 512 MiB | yes |
| target before prune (run 48032358155) | 4,874,770,334 (4.54 GiB) | 1.5 GiB | no |
| target after workspace prune | 939,943,832 (896 MiB) | 1.5 GiB | yes |

The workspace prune is required: without it the target is 3× over its cap.

Both entries were eligible, but `scripts/sonar-cache-admission.mjs` refused both saves. The shared
repository cache usage before the save was 10,854,038,649 bytes (10.11 GiB, 51 entries). The admission
limit is 10 GiB − 512 MiB headroom = 9.5 GiB, so the usage was already over the limit before this
job proposed any bytes. The job saved nothing, and its own use of the shared cache was 0 bytes.
Repository usage across the day was 9.61–10.99 GiB, which other workflows' caches set.

## Sealed report

Cache-off and cache-on runs seal the same contract: scope `linux-host-workspace-all-features`, target
`x86_64-unknown-linux-gnu`, flags `--workspace --locked --all-features --lcov`, completeness
`complete`. The LCOV SHA-256 differs only because the source commits differ
(`e3df0042…` for `2619ec5c9`, `7fe87467…` for `f6bdc0446`). A same-commit comparison with a cache hit
was not possible (see below).

## Result

- Without a cache the instrument step takes 1073–1183 s (baseline 1050 s).
- A cache hit was not measured: no run could save an entry, because the shared cache usage stays
  above the 9.5 GiB admission limit. The admission works as designed and protects the shared
  capacity.
- To measure the hit time, first bring the repository cache usage below about 8.4 GiB (9.5 GiB minus
  the 1.1 GiB proposal), then run `rust_cache=true` twice on the same commit.
- Two flaky failures were found under instrumentation: the admin interrupt test (fixed, #3316) and a
  corrupt `profraw` header in run 48052485651 (not reproduced; proposed follow-up).
