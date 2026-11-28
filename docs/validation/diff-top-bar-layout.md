# Narrow top-bar acceptance

This #2949 successor starts at #3053,
`e264fdb18440a819e77f66aadd39c60ded861996`. It addresses the overlap documented in
`diff-navigation-context.md` and the later focused acceptance report at
`I:/akra-2949-evidence-st01a21ea6/acceptance-report.md`.

## Cause and change

At a 1000x800 native Electron window, the available top bar was 712 CSS pixels
wide. Its title group shrank to 226.953125 pixels, while the group's contents
needed 306 pixels. The folder, branch, and fork controls could not shrink with
the title. They overflowed the title group and the fork button overlapped the
review button by 67.046875x24 pixels. The fork button also failed center-point
hit testing. Both split and unified reproduced this failure.

The shared top-bar CSS now wraps its existing children and grows vertically.
The title group no longer shrinks beneath those children. Its maximum width
accounts for its existing left margin. No controls are removed, reordered,
replaced, or placed behind a new menu. Wide layout keeps its 44-pixel height.

## Native regression

`desktop/test/e2e/top-bar-layout.mjs` runs the real Desktop with a disposable Git
repository, disposable Electron profile, and the committed altered fake-Gateway
recordings. It measures each top-bar element and detects overlapping rectangles.
Every button must remain within the header and pass center-point hit testing.

The same regression failed on the original bundle. It reports:

```text
narrow-split: top-bar elements overlap
first: thread-fork
second: review-toggle
width: 67.046875
height: 24
```

The fixed layout passes this matrix:

| Native window | Diff mode | Top-bar height | Overlaps | Hidden controls |
| --- | --- | --- | --- | --- |
| 1000x800 | split | 75 px | 0 | 0 |
| 1600x1000 | split | 44 px | 0 | 0 |
| 1600x1000 | unified | 44 px | 0 | 0 |
| 1000x800 | unified | 75 px | 0 | 0 |

All 13 enabled top-bar buttons keep the same forward Tab order in every case.
Disabled navigation buttons remain visible and are correctly omitted from the
Tab sequence. The test checks original snapshot identity, old-side lines 5-6,
and exact feedback-preview bytes, including tabs, repeated spaces, and newlines,
after each resize and mode change. Preview is cancelled without submitting it.
The index tree and working-tree diff remain unchanged. The fake Gateway receives
zero `turn/start` or `turn/steer` requests.

## Reproduction and evidence

```text
cd desktop
npm run e2e -- --shard 50/52
```

At this revision the shard contains `top-bar-layout.mjs`. To run it directly after
building:

```text
npm run build
node --experimental-strip-types --disable-warning=ExperimentalWarning --disable-warning=MODULE_TYPELESS_PACKAGE_JSON test/e2e/top-bar-layout.mjs
```

Set `AKRA_ELECTRON_EXECUTABLE` to an existing complete Electron runtime.
Set `AKRA_TOPBAR_EVIDENCE` to choose the evidence directory.
The local run used Electron 45.2.3 and
`I:/akra-2949-topbar-evidence-st01a21ea6`.

`before/` and `after/` each contain `bounds.json` and four native captures:
`narrow-split.png`, `wide-split.png`, `wide-unified.png`, and
`narrow-unified.png`. `runner/` contains the native runner report. Temporary
repositories, profiles, dependencies, and evidence were stored on I:.
The Electron executable was reused from C:.

These tests resize real Electron windows on a 1920x1080 display reporting
scaleFactor 1. They do not change Windows DPI, use a device-scale override, or
claim physical 4K acceptance at OS DPI 100% and 150%. That separate issue
acceptance remains unverified. No real conversations, model turns, or PR merges
are part of this test.
