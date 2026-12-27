# Cutting Optimization Research Log

<!-- research-log-sync-index
goal
base-fixture
metrics
old-metric-issues
quality-frame
history-to-v28
v29-v33-group-shift
v34-geometry-penalties
v39-group-shift-visual
v40-corridor-audit
v41-zone-penalty-profile-pool
workspace-state
research-approach-conclusions
next-hypotheses-v42-v53
working-rules
v55-v58-performance
v59-v61-next
v63-packingsolver
v64-constructive-portfolio
v65-cpsat-verifier
v66-sat-feasibility
v67-ladder-benchmark
v59-v61-productionization-a-cut-quality
v59-v61-productionization-b-async-postprocess
v70-nested-approach-parity
v71-nested-aware-lns
v72-remnant-telemetry
v73-nested-remnant-accept
v70-group-shift-remnant-audit
v71-guarded-group-shift-metrics
v72-anchor-perimeter-group-shift
v73-profile-pool-group-shift-quality
v74-profile-pool-candidate-quality-audit
v75-backfill-headroom-spike
v76-backfill-prototype
v77-vacuum-compact-left-profile
v78-vacuum-width-first
v79-bounded-placement-refinement
v80-dense-cut-trees
v81-nested-blocks
v82-sparse-sheets
v83-unusable-strips
v84-filter-contours
v85-film-edges
v86-ga-cancellation
v87-window-bounds
v88-cuttable-offcuts
v89-slender-parts
v90-reachable-lengths
v91-transfer-chains
v92-film-marks
v93-large-offcuts
v94-pattern-index
v95-film-transfer
v96-equivalent-constructions
v97-usable-sheet-remainders
v98-batch-lengths
v99-contour-storage
v100-film-restarts
v101-repeated-patterns
v102-distinct-orders
v103-matching-edges
v104-fixed-sheet-edges
-->

Language: English.

This document is the English synchronized companion to
`cutting-optimization-research-log.ru.md`. Both files must keep the same
`research-log-sync-index` and must be updated together when final research
findings are promoted from drafts.

## Goal

Freecut is a Rust HTTP service for 2D rectangular cutting optimization. The
practical goal is not only to minimize mathematical waste, but to produce dense,
inspectable layouts that are useful in manufacturing:

- use the minimum number of stock sheets;
- maximize useful density on each used sheet;
- avoid internal corridors and fragmented empty zones;
- keep the remaining offcut as one large reusable region, preferably near an
  edge or corner;
- support both `nested` and `guillotine` modes, but compare them with the same
  visual/remnant metrics;
- test new hypotheses in separate branches from `main`;
- store generated SVG/PNG artifacts under `ai_docs/tmp`, not in `C:/tmp`.

The key visual-quality requirement is that parts should form one compact mass.
If a small group of edge parts can be shifted toward the main mass and the inner
gap is pushed outward, that can be more valuable than merely attaching parts to
the stock edge.

## Base Fixture And Theoretical Limit

Primary benchmark: `tests/fixtures/multisheet_varied_4sheets.json`.

Important dimensions:

- stock: 2070 x 2800 mm;
- trim: 10 mm on every side;
- usable area: 2050 x 2780 = 5.699M mm2;
- total item area: about 20.96M mm2;
- area lower bound: 4 sheets;
- useful target: 4 sheets with no unplaced items and visually compact remnants.

The old poor baseline was 5 sheets and about 26.46% waste. The meaningful
material breakthrough is reaching 4 sheets and about 8.07% waste.

## Main Metrics

Metrics must be interpreted in layers:

- hard validity: no overlaps, all constraints respected, no unplaced parts;
- material objective: sheet count first, then waste percent;
- per-sheet utilization: minimum and average utilization across used sheets;
- visual/remnant objective: fewer internal corridors, larger connected remnant,
  compact anchored part group;
- runtime objective: online latency for normal API usage vs high-quality/offline
  mode for expensive jobs.

Sheet count dominates waste. A layout using fewer sheets is usually better even
when visual compactness is not perfect. Within the same sheet count, visual
remnant quality becomes important.

## Old Metric Issues

Several earlier experiments showed that numeric metrics can disagree with visual
inspection. A layout can have acceptable waste but still contain internal gaps
that split the remnant into unusable fragments. The metric system must avoid
rewarding layouts that look mathematically acceptable but are practically poor.

The main lesson is that scoring should not only ask "how much empty area exists",
but also "where is it" and "is it reusable as one connected region".

## Quality Frame

The working quality frame is:

1. Minimize sheet count.
2. Minimize total waste for that sheet count.
3. Prefer dense connected groups of parts.
4. Push empty space outward to the sheet boundary.
5. Penalize internal corridors and fragmented offcuts.
6. Keep runtime acceptable for the selected quality mode.

This frame keeps the user-visible goal aligned with algorithmic selection.

## Compressed History To V28

The early research stages explored GA parameters, zone penalties, profile pools,
layout scoring, and visual audits. The important cumulative finding was that
pure GA tuning was not enough. Some layouts needed post-processing or alternate
construction logic because the optimizer could converge to layouts with
unwanted internal gaps.

The work before V28 created enough instrumentation to compare layouts, but the
visual-quality objective still needed stronger operational logic.

## V29-V33: Group Shift

Group shift was introduced to address the visual problem where a corridor
between a small edge group and the main body remains even though a simple group
movement would remove it.

The important principle is group movement, not only single-part movement. Moving
one part can merely move the corridor elsewhere. Moving the whole small group
toward the main cluster can push the corridor to the outer edge and create a
better reusable remnant.

Visual inspection indicated that group shift was under-valued by the original
metrics. It should be treated as a strong post-processing idea and combined with
future engines rather than discarded.

## V34: Geometry Penalties

V34/V34b tested geometry penalties inside the GA. The direction helped expose
where scoring needed to change, but it did not fully solve the visual remnant
problem by itself. It was too easy to tune one numeric penalty while missing the
actual visual goal.

The practical takeaway is that geometry penalties should support selection, but
not replace explicit compactness/remnant logic.

## V39: Group Shift And Visual Metric Recheck

V39 re-evaluated group shift with visual metrics. The result reinforced that
previous metrics were too weak: visually better layouts could be scored as
neutral or worse.

The lesson is that group-shift effects must be measured with before/after
metrics such as gap corridor reduction, connected empty region size, and compact
group movement, not just waste percent.

## V40: Corridor/Compactness Audit

V40 focused on identifying corridors and compactness defects. This line of work
is important because it makes the visual problem measurable. A good audit should
detect empty lanes between groups and determine whether they can be pushed out
with low-cost moves.

## V41: Expanded Zone Penalty Profile Pool

V41 expanded profile-pool scoring with zone penalties. It helped search more
variants, but the deeper conclusion remained the same: scoring needs to prefer
compact part groups and usable remnants, not only lower raw waste.

## Workspace State

The research workflow now uses separate branches/worktrees for hypotheses.
Large generated inputs, SVGs, PNGs, solver outputs, and temporary dependencies
belong under `ai_docs/tmp` and are not tracked by Git.

The versioned research log now lives in `docs/research/`, while intermediate
branch notes should live in `docs/research/drafts/`.

## Research Approach Conclusions

The original research approach was broadly correct: profile pools, visual
metrics, group shift, and alternative engines are all relevant. The strongest
correction is that metric design had to be upgraded. The system must account for
visual remnant quality and connected offcuts, otherwise it can reject layouts
that are visibly better.

## Next Hypotheses V42-V53

The next-stage hypotheses focused on visual remnant scoring and profile-pool
selection:

- V42: audit visual remnant metrics;
- V43: include remnant score in profile-pool selection;
- V44: accept group shift by remnant score;
- V45: repair one bad sheet / merge inter-sheet zones;
- V46: parity tests for visual metrics;
- V47: visual benchmark set;
- V48: profile-pool dual-zone telemetry;
- V49: visual-zone-first profile-pool selection;
- V50: quick V49 profile-pool benchmark;
- V51: sheet-count bucket lead guard;
- V52: seed-offset rescue benchmark;
- V53: contact-aware group-shift signal in profile-pool.

The shared theme is to make visual quality visible to the optimizer and not only
to manual inspection.

## Working Rules

- New implementation experiments should be done in separate branches from
  `main`.
- Best SVG/PNG artifacts should be stored under `ai_docs/tmp`.
- Final conclusions should be written to the canonical research log.
- Intermediate notes should be written to `docs/research/drafts/` and promoted
  only after the hypothesis is complete.
- Russian and English research-log versions must stay synchronized.

## Performance / Latency / Scale Research V55-V58

V55-V58 tested whether Freecut can provide useful results quickly instead of
only relying on longer GA runs.

V55/H1 added a best-partial path via a synchronous heuristic seed. This made the
system more robust when the full optimizer is interrupted or time-limited.

V56/H2 added multi-heuristic construction seeds. This improved the floor of
layout quality and helped avoid obviously poor starting points.

V57/H3 tested parallel full-budget restarts. The result was neutral and should
not be merged as a major direction without stronger evidence.

V58/H5 added `engine=heuristic`, an instant non-GA path. It is useful for low
latency and as a baseline, but not sufficient as the only quality engine.

The synthesis from V55-V58 is that Freecut needs a portfolio of strategies:
fast construction for latency, GA/heuristics for normal use, and higher-quality
methods for hard jobs.

## V59-V61 Next

The promising next hypotheses were:

- V59: per-sheet decomposition;
- V60: better bin/sheet assignment for minimizing sheet count;
- V61: anytime GA/LNS behavior.

These directions are relevant because many failures are not small placement
mistakes but allocation and repair problems across sheets.

## V63 PackingSolver

V63 tested `fontanf/packingsolver` as an external C++ sidecar/alternative
engine.

Key integration facts:

- built locally under `ai_docs/tmp/external/packingsolver`;
- Freecut dimensions were scaled to integer units;
- effective gap `kerf + spacing = 6.5mm` was passed as `--cut-thickness 65`
  at scale 10;
- trims were represented as hard trims in the PackingSolver bins CSV;
- tree-search-only mode worked without an LP solver;
- HiGHS-enabled builds also worked when `--linear-programming-solver highs` was
  passed.

Main fixture result:

| Engine | sheets | waste% | time |
|---|---:|---:|---:|
| Freecut defaults | 5 | 26.46 | about 3s wall |
| Freecut `engine=heuristic` | 5 | 26.46 | about 25ms wall |
| PackingSolver tree-search, 2s budget | **4** | **8.07** | about 36ms wall |

Extended runs:

| Case | Freecut heuristic | PackingSolver |
|---|---:|---:|
| repeat-factor 5 / 200 items | 20 sheets | 20 sheets |
| repeat-factor 10 / 400 items | 40 sheets | **39 sheets** |

Conclusion: PackingSolver is a serious high-quality engine candidate. It can
find sheet-count improvements that the current Freecut engine misses. It is not
a drop-in replacement for low-latency large requests, but it is suitable for
`engine=packingsolver`, `quality_mode=high`, or an auto-quality portfolio.

## V64 Constructive Portfolio

V64 implemented an independent Python MaxRects-style constructive portfolio with
several sort orders and placement rules (`bssf`, `baf`, `bl`, `contact`). It did
not call `cut-optimizer-2d`.

Measured results:

| Case | Mode | candidates | sheets | waste% | lower bound |
|---|---|---:|---:|---:|---:|
| main fixture | deterministic only | 24 | 5 | 26.46 | 4 |
| main fixture | +200 random/noisy restarts | 824 | **4** | **8.07** | 4 |
| repeat-factor 10 | deterministic only | 24 | 40 | 8.07 | 37 |
| repeat-factor 10 | +100 random/noisy restarts | 424 | 40 | 8.07 | 37 |

Visual inspection confirmed that the 4-sheet result was valid and materially
strong, but not yet ideal for connected remnants. Some internal empty zones
remained.

Conclusion: V64 is important because it shows that a cheap internal engine can
escape the 5-sheet local minimum on the main fixture. Deterministic construction
alone was not enough; order diversity and placement-rule portfolio created the
win. For larger repeated batches it did not match PackingSolver, so it should be
used as an internal seed/portfolio engine, not as a full replacement.

## V65 CP-SAT Verifier

V65 tested OR-Tools CP-SAT with fixed sheet count and `NoOverlap2D`.

Cold CP-SAT was not effective on the 40-piece main fixture:

| Case | Mode | status | sheets | time |
|---|---|---|---:|---:|
| tiny `optimize_valid.json` | no hint | OPTIMAL | 1 | about 19ms |
| main fixture | no hint, 30s | UNKNOWN | 4 | about 30s |
| main fixture | no hint, 10s | UNKNOWN | 5 | about 10s |
| main fixture | V64 SVG hint | OPTIMAL | **4** | about 0.85s |
| main fixture | V64 SVG hint + `--fix-hint` | OPTIMAL | **4** | about 18ms |

Conclusion: CP-SAT should not be prioritized as a standalone optimizer for
normal jobs. Its strong role is validation: with a complete hint it can verify a
layout very quickly and can be used for tests, overlap/gap validation, and
small-instance exact checks.

## V66 SAT Feasibility

V66 estimated the scale of naive SAT/MaxSAT/exact-cover encodings.

Main 40-piece fixture:

| grid step | candidate vars | pair upper bound |
|---:|---:|---:|
| 100mm | 90,232 | 990,330,388 |
| 50mm | 349,800 | 14,881,999,452 |
| 10mm | 8,521,248 | 8,830,576,090,976 |
| 0.5mm | 3,367,732,800 | 1,379,257,841,659,171,520 |

Repeat-factor 10:

| grid step | candidate vars | pair upper bound |
|---:|---:|---:|
| 100mm | 8,346,460 | 938,863,061,950 |
| 10mm | 788,215,440 | 8,372,979,935,293,040 |
| 0.5mm | 311,515,284,000 | 1,307,819,119,935,102,965,600 |

Conclusion: naive grid SAT/MaxSAT is not practical for this service. A possible
future SAT/exact-cover direction is only hybrid: generate a small set of
candidates from V64/PackingSolver/current layouts and use exact selection,
repair, or verification.

## V67 Ladder Benchmark

V67 tested practical scale from small cases to about 50 sheets using deterministic
generated cases from the main fixture.

Main ladder, sheet count:

| LB | pieces | Freecut heuristic | V64-style constructive | PackingSolver 1s |
|---:|---:|---:|---:|---:|
| 8 | 68 | 9 | 8 | 8 |
| 15 | 141 | 16 | 16 | 15 |
| 20 | 203 | 21 | 21 | 20 |
| 25 | 251 | 27 | 26 | 26 |
| 40 | 414 | 43 | 43 | 42 |
| 50 | 527 | 54 | 53 | 52 |

Higher-budget PackingSolver:

| LB | pieces | Constructive | PackingSolver 5s | PackingSolver 10s |
|---:|---:|---:|---:|---:|
| 25 | 251 | 26 | **25** | not run |
| 40 | 414 | 43 | 41 | not run |
| 50 | 527 | 53 | 52 | **51** |

Conclusions:

- Jobs up to about 7 sheets are not the main problem; all engines normally hit
  the lower bound.
- The first practical split appears at LB=8: Freecut heuristic uses 9 sheets,
  while constructive and PackingSolver hit 8.
- From LB=15 upward, PackingSolver is consistently best.
- At LB=50 the best measured result is PackingSolver 10s: 51 sheets versus lower
  bound 50, while Freecut heuristic needs 54 and constructive needs 53.
- The portfolio direction is confirmed, but 50-sheet production quality needs
  more than short PackingSolver runs: high-quality mode, constructive seeds,
  compact/group-shift scoring, and possibly longer/offline budgets.

## V59/V61 Productionization A: `cut_quality` Profile

- Branch: `feat/freecut-quality-profile`; draft:
  `docs/research/drafts/2026-06-18-cut-quality-profile.md`.
- The low-level `consolidate`/`lns` post-process knobs were collapsed into one
  request parameter for `engine=heuristic`: `cut_quality: fast | balanced | max`.
- Profile mapping:
  - `fast` = floor only;
  - `balanced` = consolidate (FFD);
  - `max` = consolidate + lns (`max_iters=4000`).
- Explicit `consolidate`/`lns` objects override the profile; `engine=ga`
  ignores `cut_quality`; absent parameter keeps previous behavior.
- This is a resolution-layer wrapper over existing V59/V61 behavior, not a new
  optimizer-quality change; the never-regress contract still applies.
- Prod profile (1.5cpu/512m), single N50 (524 parts): `fast` 285ms/45 sheets,
  `balanced` 301ms/45 sheets, `max` 12.9s/43 sheets (-2, waste 13.2% -> 9.2%).
  On this single instance `balanced` matched `fast`; the headline consolidation
  `-11` is a grid-aggregate result, not this one-instance result.

## V59/V61 Productionization B: Async-Safe + Bounded Post-Process

- Branch: `feat/freecut-async-postprocess`; draft:
  `docs/research/drafts/2026-06-18-async-postprocess.md`.
- The synchronous consolidate+lns post-process was moved off the async runtime
  thread into `tokio::task::spawn_blocking`, mirroring GA restarts. Previously,
  deep (`lns`) requests blocked a tokio worker for the whole deadline.
- Concurrency decision: each request already holds its `optimize_semaphore`
  permit for its full lifetime, so deep jobs remain bounded by
  `MAX_CONCURRENT_OPTIMIZE`; no separate deep cap is needed.
- Admission queue: over-cap requests now wait for a permit up to
  `OPTIMIZE_QUEUE_WAIT_MS` (new config, default 60s) instead of returning an
  immediate `429`; `0` restores immediate reject. With live cap=1, two
  concurrent deep N30 jobs both returned 200, the second waited about 6s, no
  429.
- Prod profile (1.5cpu/512m, `MAX_CONCURRENT_OPTIMIZE=2`), two concurrent deep
  N50 jobs while polling `/health/ready`:
  - inline before `spawn_blocking`: health p95 **3964ms**, max timeout, **2
    timeouts**; both async workers were occupied and deep jobs serialized
    (~26.5s wall);
  - `spawn_blocking`: health p95 **7.8ms**, max 124.9ms, **0 timeouts**
    (~12.5s);
  - results were identical (N50 = **43 sheets**, deterministic); this is an
    execution-context change only.
- True deep-mode cost on the prod profile: N50 `max_iters=4000` is about
  **13.1s** wall on 1.5cpu versus about 2-3s on the 3-cpu dev box; keep
  `MAX_CONCURRENT_OPTIMIZE` small in production.

## V70: Nested Parity Of V28+ Approaches

- Branch: `feat/nested-approach-parity`; draft:
  `docs/research/drafts/2026-06-18-nested-approach-parity.md`.
- Question: how equally do the approaches accumulated since V28 apply to
  improving the nested (non-guillotine) layout, judged on both hard metrics
  (sheets, waste%) and visual remnant quality. Scope: in-service only (V63/V64/
  V65/V66 external engines classified by logic, not re-run).
- Both modes are first-class in code (every construction/post-process branch
  switches `build_nested_heuristic` / `build_guillotine_heuristic`), so nearly
  every V28+ approach is logically applicable to nested. The only
  guillotine-specific item is the V63 PackingSolver binding
  (`rectangleguillotine`); MaxRects (V64) and CP-SAT NoOverlap2D (V65) are
  actually nested-friendly.
- Logic classes by transfer quality:
  - orchestration / runtime / selection (profile pool, seed rescue, fast path,
    cut_quality, async/queue, partition) — mode-agnostic, apply **equally**;
  - geometric repacks (consolidate, lns, bin assignment) — apply, same
    hard-metric win at small/mid N, but weaker at scale;
  - visual / remnant scoring (V40–V53, group_shift) — least transferable; it was
    calibrated on guillotine corridor waste and was never made mode-aware.
- Empirical parity (current `main` binary), guillotine vs nested:
  - N20/N35: identical sheets and identical lns improvement (-1 sheet, same
    waste) on both modes — hard-metric parity holds.
  - N50: nested lns reaches **44 sheets / 11.2%** vs guillotine **43 / 9.2%**
    (one sheet worse) and finishes faster (6.2s vs 13.6s) — at scale the nested
    repack converges to a worse local optimum, so parity breaks.
  - Visual: nested is consistently more fragmented at the floor (frag 1.6–1.9 vs
    1.3–1.5; largest-free 0.88–0.93 vs 0.94–0.99) and lns does not repair it; no
    in-service approach has a nested-aware remnant objective.
  - group_shift / partition produced no sheet change and negligible visual delta
    on either mode for the tested mix.
  - Nested construction is ~2–3x faster than guillotine, so latency is not the
    nested blocker.
- Conclusion: most V28+ approaches transfer to nested in principle and on hard
  metrics at moderate scale. The concrete nested-improvement work is (a) a
  stronger nested-aware repack/LNS for large N and (b) a mode-aware
  visual/remnant objective — two next hypotheses for a dedicated branch.

## V71: Nested-Aware LNS Window For Large N

- Branch: `feat/nested-aware-lns`; draft:
  `docs/research/drafts/2026-06-18-nested-aware-lns.md`. Implements hypothesis 1
  from V70 (close the nested N50 parity gap: 44/11.2% vs guillotine 43/9.2%).
- Finding: the gap was a destroy-window-size problem, not an iteration-budget
  problem. On nested N50, raising `max_iters` to 8k/16k stayed at 44; raising the
  LNS destroy window to `max_window=6` reached **43 / 9.2%** (guillotine parity).
  The threshold is sharp: `max_window=5` still missed (44), `max_window=8`
  overshot back to 44, and `window_ga_ms` did not help. Minimal winning config:
  `max_window=6, max_iters=4000` (~9.9s).
- Why nested: the free-rectangle repack must pool a wider window (6 sheets) to
  find the rearrangement that drops a sheet; guillotine finds it at 4. Guillotine
  at `max_window=6` also stays 43 but only gets slower (21.6s vs 13.8s), so it
  keeps 4.
- Change: `resolve_lns_config` makes the `cut_quality=max` LNS window mode-aware
  — `nested` => 6, `guillotine` => 4 (`max_iters=4000` unchanged). Only the
  profile expansion is affected; an explicit `params.lns.max_window` overrides.
- Result via profile: nested N50 now **43 / 9.2%** (was 44 / 11.2%), guillotine
  unchanged at 43, no regression at N20/N35, nested deep still faster than
  guillotine (9.8s vs 13.9s). Tests: `cut_quality_max_lns_window_is_mode_aware`
  plus updated guillotine-default assertion; gates green (79 pass).
- Still open: visual remnant parity (nested frag 1.7 vs guillotine 1.4) — that is
  hypothesis 2 (mode-aware visual/remnant objective), not addressed here.

## V72: Honest Visual-Remnant Metric

- Branch: `feat/remnant-telemetry`; draft:
  `docs/research/drafts/2026-06-18-remnant-telemetry.md`.
- Motivation: the V70 nested visual gap used a crude external raster proxy.
  Built a trustworthy in-service metric and confirmed/refuted the gap.
- The existing candidate metrics measure free *area*, not *connectivity*:
  `bbox_void` said nested was at parity (7.08M vs 6.99M, +1.3%) and `corner_free`
  even favoured nested — neither can tell one big offcut from many staircase
  notches of equal area.
- New `remnant_metrics` (`summary.remnant`): rasterize each used sheet on a 20mm
  grid, flood-fill empty cells into connected regions. Reports `free_fragments`,
  `largest_free_mm2`, `largest_free_frac`, `mean_sheet_largest_free_frac`.
  Computed once at response build, gated on `include_svg`; O(cells), no hot-loop
  cost. Unit-tested (L-shape => 1 fragment/frac 1.0; central bar => 2/0.5).
- Finding — the gap IS real by connectivity. N35 `cut_quality=max`: guillotine
  free_fragments 49 / mean_sheet_largest_free_frac **0.900**; nested 65 /
  **0.795**. Visual confirmation (emptiest sheet rendered to `ai_docs/tmp`):
  guillotine = clean aligned columns + one L-shaped remnant; nested packs *more*
  parts (22 vs 12) with a large bottom remnant but small internal staircase
  notches between mismatched parts. Eye and metric agree; `bbox_void` did not.
- Conclusion: the connectivity metric corrects the misleading `bbox_void` parity
  and gives a measurable target (`mean_sheet_largest_free_frac`). Nested's failure
  mode is internal staircase notches, not a fragmented main offcut. Re-justifies a
  remnant-aware nested step with a real objective. Metric is mode-agnostic infra,
  useful independent of any nested fix.

## V73: Nested Remnant-Aware LNS Acceptance — Rejected

- Branch: `feat/nested-remnant-accept`; draft:
  `docs/research/drafts/2026-06-18-nested-remnant-accept.md`.
- Tried (Phase 1 Component 2): in `lns_refine`, let nested equal-sheet repacks
  also be accepted when they increase the consolidated corner remnant
  (`corner_free_area_units`) without reducing `max_sheet_free_area`, to pull free
  space out of internal staircase notches.
- Rigorous A/B (4-seed sweep, nested N35 `cut_quality=max`, `lns.max_window=6`):
  remnant gain marginal and within noise (`mean_sheet_largest_free_frac` 0.916 vs
  baseline 0.894, seed spread 0.82–0.94), **but the change regressed sheet count
  on 2 of 4 seeds** (31 vs 30) — the corner-aware acceptance diverts the LNS off
  a sheet-drop trajectory. Sheet count is the #1 priority, so this is disqualified.
- The real finding: at `max_window=6` the **baseline** nested remnant is already
  at parity with guillotine (mean ~0.894 vs ~0.90). The V72 gap (0.795) was a
  `max_window=4` artifact — V71's wider window closed both the sheet-count gap and
  the remnant gap. Component 2 chases an already-closed gap and risks a sheet.
- Decision: rejected; the `lns_refine` change is reverted (no code shipped). The
  V72 remnant metric stays. A safer future option (only if remnant is pushed
  further) is a post-LNS same-sheet-count corner pass that cannot regress sheets;
  not pursued now (headroom within noise at window=6).

## V70 Group Shift Remnant Audit

- Branch: `feat/v70-group-shift-remnant-audit`; draft:
  `docs/research/drafts/2026-06-18-v70-group-shift-remnant-audit.md`.
- Added `scripts/test_v70_group_shift_remnant_audit.py` to evaluate `group_shift`
  as a paired remnant-quality post-process, not only through waste-region counts.
- Metric split:
  - `topology_score`: free-space/remnant topology;
  - `part_contact_mm`: adjacency length between parts at `kerf + spacing`;
  - `remnant_score = topology_score + 0.25 * part_contact_ratio`.

Result on the 12-seed guillotine fixture:

| run | moved | improved | worsened | moves | parts | delta score | delta topology | delta contact |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| pass1 | 11 | 11 | 0 | 11 | 16 | +0.0199016 | 0 | +9476mm |
| pass4 | 11 | 9 | 2 | 28 | 38 | -0.0083389 | -0.0235249 | +7231mm |
| pass8 | 11 | 9 | 2 | 29 | 39 | -0.0074568 | -0.0235249 | +7651mm |

Conclusion: the user hypothesis is confirmed in a measurable way: group shifting
often improves visible compactness through increased part contact. But multi-pass
chain shifting is unsafe without a paired acceptance guard.

## V71 Guarded Group Shift Metrics

- Branch: `feat/v71-guarded-group-shift-metrics`; draft:
  `docs/research/drafts/2026-06-18-v71-guarded-group-shift-metrics.md`.
- Code change: moved the V70 paired quality metric into the actual `group_shift`
  candidate guard.
- Guard formula:
  - `topology_score_after >= topology_score_before`;
  - `part_contact_mm_after > part_contact_mm_before`;
  - combined score improves.
- Added telemetry to `summary.group_shift`: `quality_guard_rejections`,
  `quality_score_*`, `topology_score_*`, `part_contact_*_mm`.

Same fixture comparison:

| run | moved | improved | worsened | moves | parts | rejected | delta score | delta topology | delta contact |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| V70 pass8 | 11 | 9 | 2 | 29 | 39 | n/a | -0.0074568 | -0.0235249 | +7651mm |
| V71 pass4 | 11 | 11 | 0 | 25 | 35 | 9 | +0.0185736 | 0 | +8844mm |
| V71 pass8 | 11 | 11 | 0 | 25 | 35 | 9 | +0.0185736 | 0 | +8844mm |

Conclusion: V71 is the strongest production candidate in this line. The guard
removed the observed topology regressions while preserving and increasing total
part-contact improvement. Practical setting remains `max_passes=4`.

## V72 Anchor Perimeter Group Shift

- Branch: `feat/v72-anchor-perimeter-group-shift`; draft:
  `docs/research/drafts/2026-06-18-v72-anchor-perimeter-group-shift.md`.
- Added anchor-perimeter/refined side-group candidate generation after V71's
  quality guard.

Result:

| run | moved | improved | worsened | moves | parts | rejected | perimeter candidates | delta score | delta topology | delta contact |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| V71 pass4 | 11 | 11 | 0 | 25 | 35 | 9 | n/a | +0.0185736 | 0 | +8844mm |
| V72 pass4 | 11 | 11 | 0 | 25 | 35 | 9 | 650 | +0.0185736 | 0 | +8844mm |
| V72 pass8 | 11 | 11 | 0 | 25 | 35 | 9 | 723 | +0.0185736 | 0 | +8844mm |

Conclusion: V72 is a useful negative result. It generated many additional
candidates but produced the same final quality as V71, so the extra candidate
source should not be promoted as-is.

## V73 Profile Pool Group Shift Quality

- Branch: `feat/v73-profile-pool-group-shift-quality`; draft:
  `docs/research/drafts/2026-06-18-v73-profile-pool-group-shift-quality.md`.
- Added profile-pool telemetry for guarded group-shift quality and compared the
  quality-aware winner against the legacy winner.
- Unit validation: `cargo test profile_pool -- --test-threads=1` passed
  (18 tests).

Benchmarks:

| run | rows | quality changed winner | note |
|---|---:|---:|---|
| seed 11/13 with seed-offset rescue | 4 | 0 | V73 matched V71 exactly. |
| seeds 1..12, no rescue, no SVG | 24 | 0 | Current and legacy profile_pool winner matched on every row. |

Conclusion: V73 is useful telemetry and a valid unit-level selection rule, but
not a production quality improvement on the current fixtures. Existing
profile_pool candidates usually differ before the new quality tie-breaker is
reached.

## V74 Profile Pool Candidate Quality Audit

- Branch: `feat/v74-profile-pool-candidate-quality-audit`; draft:
  `docs/research/drafts/2026-06-18-v74-profile-pool-candidate-quality-audit.md`.
- Added `scripts/test_v74_profile_pool_candidate_quality_audit.py`.
- Method: run each `zone_penalty` profile as a standalone candidate, collect
  sheets/zones/lead/corner/group_shift quality, and compare legacy ordering with
  V73 quality-aware ordering.
- Benchmark: seeds 1..12, profiles `[0.2,0.3,0.4,0.5,0.6,0.8]`, off/on
  group_shift, 144 candidate rows.

Result:

| candidate groups | rows | quality winner differed from legacy |
|---:|---:|---:|
| 24 | 144 | 0 |

Conclusion: the next bottleneck is not profile_pool ordering. The current
candidate set does not contain better same-sheet/same-zone layouts for quality
scoring to select. Next work should generate structurally different candidates or
targeted repair candidates before investing more in scoring formula changes.

## V75: Backfill Headroom Spike (measurement-only)

- Branch: `feat/backfill-spike`; draft:
  `docs/research/drafts/2026-06-18-v75-backfill-headroom-spike.md`.
- Question before building a backfill / sheet-count post-optimization: does the
  current LNS leave real sheet-count headroom at large N? No code change; the
  `cut_quality=max` machinery was swept over LNS window {6,8} and iters
  {4000,8000} on part mixes whose area lower bound is ~40 and ~50 sheets.
- Results (best sheets vs area lower bound):
  - LB~40 (N50, 524 parts): best **43** (guillotine w6/w8; nested w6) → **+3**;
  - LB~50 (N64, 670 parts): best **54** (guillotine w8) → **+4**.
- Findings: the gap is **structural, not budget** — widening the window to 8 and
  doubling iters barely moves it (LB40 stays 43; LB50 55→54). It is also
  **provably beatable**: V67 measured PackingSolver 10s at 51 for LB50 (vs our
  54), ~−3 sheets. nested is at parity at LB40 (43) but ~2 worse at LB50 (56 vs
  54), and `w8` overshoots for nested (consistent with V71).
- Conclusion: backfill targets a real ~3–4-sheet structural gap over the area
  lower bound that LNS tuning cannot close. Justifies a backfill / freeze-and-nibble
  prototype (own branch), measured against this baseline (43 @ LB40, 54 @ LB50)
  and the area lower bound. This is a sheet-count lever, not a remnant one
  (remnant settled by V71).

## V76: Backfill "Freeze-And-Nibble" Prototype — Rejected

- Branch: `feat/backfill-prototype` (on V75); draft:
  `docs/research/drafts/2026-06-18-v76-backfill-prototype.md`.
- Built (then reverted): `params.backfill`, a post-`lns` pass that takes the
  emptiest sheet and relocates all its parts into the existing free space of the
  other sheets (maximal-empty-rectangles insert, no repack, no rotation);
  accepts only a strict sheet-count drop, so it cannot regress. 4 unit tests
  green (free-rect correctness, drains 2→1, never regresses).
- Measurement (LB40/LB50, `cut_quality=max` ± backfill): **zero** additional
  drops — guillotine 43/55 and nested 43/56 unchanged with backfill on (wall
  +~50ms, ran and found nothing).
- Why — structural: after `lns` the receiving sheets are ~95%+ full; their free
  space is small staircase notches with no absorbing capacity. Draining a
  ~22-part emptiest sheet needs all its parts to fit those notches — they do not.
  Naive insert-without-repack is therefore ≤ `lns`/`consolidate`: where there is
  room the window repacks already use it, where there is none backfill cannot
  create it. (The unit test confirms it works when capacity exists; it just never
  does on real floor layouts.)
- Decision: rejected, code reverted. The V75 gap is real but needs **global
  repacking**, not local insertion — consistent with V67 (PackingSolver reaches
  51 at LB50 vs our 55). Next sheet-count lever is engine-level (PackingSolver
  integration / V64 constructive portfolio), not a post-process.

## V77: Vacuum Compact-Left Profile Validation

- Branch: `cdx/vacuum-layout-profile`.
- Context: reviewing `E:\Project\2D_CAD\poc-dxf\poc-dxf_v1` showed that
  `vacuum_layout.py` is a separate single-sheet vacuum engine with
  `length/width/optimal` selection, homogeneous row enumeration, and a general
  shelf fallback. Its key placement rule, however, is `distributed_positions`:
  remaining slack is spread across the table. That matches the old "cover the
  vacuum table" idea, but conflicts with the latest user requirement: parts
  should **cluster** near the left/top edge, and slack should move outward rather
  than becoming internal corridors.
- Implementation: keep the vacuum path as a separate `layout_mode = "vacuum_table"`,
  but replace distributed placement with compact left/top placement; after
  placed/coverage, scoring now prefers a smaller occupied bbox and lower edge
  offset instead of maximum span.
- Practical HTTP run: sheet 2800 x 1050, 11 parts 600 x 300, `kerf_mm=80`,
  `spacing_mm=0`, `stock.qty=1`.

| direction | chosen | placed | unplaced | min clearance | used bbox |
|---|---|---:|---:|---:|---|
| width | width | 11/11 | 0 | 80 mm | 2640 x 980 @ (0,0) |
| height | height | 8/11 | 3 | 80 mm | 2640 x 680 @ (0,0) |
| optimal | width | 11/11 | 0 | 80 mm | 2640 x 980 @ (0,0) |

- Visual artifacts: JSON/SVG/PNG for `width`, `height`, and `optimal` were saved
  locally under `ai_docs/tmp/sketchcut_vacuum_20260623_222255`.
- Tests: `cargo test` — 85 passed / 0 failed / 6 ignored; after renaming the
  test, `cargo test optimize_vacuum_table` — 3 passed.
- Conclusion: for vacuum layouts, the right direction is not to copy `poc-dxf`
  exactly. Use it to justify a separate profile and its direction sweep, but keep
  this service's profile focused on compact left/top clustering with strict kerf.
  Next mixed-size tests should check whether vacuum mode also needs local
  group/anchor compaction to pull edge shelf groups toward the main mass without
  losing placed count.

## V78: Vacuum Width-First Rows Across Table Loads

- Branch: `feat/vacuum-width-first`.
- Motivation: mixed-size vacuum jobs were packed greedily one sheet at a time
  and could consume film length before pairing parts that complete the table
  width on the next load. Repro: 1050 x 1100 table, two loads, gap 50, two
  600 x 400 and two 400 x 600 non-rotatable parts. The old result was 3 + 1;
  the required result is two `400 + 50 + 600` rows, or 2 + 2.
- Axis contract: for `direction: "optimal"`, physical width is the shorter
  original stock axis before trim. Portrait 1050 x 2080 therefore selects
  `width`; legacy landscape 2080 x 1050 selects `height`. Explicit `width` and
  `height` retain their raw API-axis meaning.
- Implementation: a dedicated bounded planner evaluates deterministic seed
  parts, builds rows with one-step width-fill lookahead, then uses BFD to assign
  indivisible rows to table loads. Search is capped at
  `clamp(N * 2000, 50k, 2M)` probes; exhaustion keeps the legacy same-axis shelf
  plan. The new plan is accepted only if it does not lose parts, increase
  unplaced instances, or add loads, and only after bounds and instance
  conservation validation.
- Regressions cover exact mixed-size geometry, transposed stock, pre-trim axis
  selection, `qty_limit`, and existing vacuum scenarios.

## V79. Bounded refinement of the selected layout

V73 showed that changing the LNS acceptance rule could cost a sheet. A separate final pass lets us compare complete solutions for rectangular parts on uniform stock. See the [API specification](../API_SPEC.md#final-layout-selection) for limits and acceptance criteria.

- [RectangleBinPack](https://github.com/juj/RectangleBinPack/blob/master/MaxRectsBinPack.cpp) illustrates choosing the next rectangle by fit. [rectpack](https://github.com/secnot/rectpack) provides a useful range of orderings and placement rules. We evaluate permitted orientations together and consider a small number of fitting pieces at a time.
- Refine mixed stock dimensions in separate groups of whole sheets. For guillotine jobs that exceed a single window, interleave sheets to diversify the patterns in each group. Repeated demand can fill several sheets from one pattern while retaining every instance number.
- [PackingSolver](https://fontanf.github.io/packingsolver/internals/rectangle.html) combines tree search with waste estimates. For difficult small sets, retain multiple exposed contours. For repeated demand, use [value correction](https://fontanf.github.io/packingsolver/internals/generic_algorithms.html) and reuse dense sheet patterns with distinct instance IDs.
- The [lower bounds](https://fontanf.github.io/packingsolver/internals/rectangle/dual_feasible_functions.html) apply to the extra rectangular-clearance constructions. A tight sheet bound still leaves room to improve the shape of the offcut. Compare corner rectangles before and after reserving a future gap, occupied bounding boxes and utilization excluding the least-filled sheet.
- Check recursive cuts before accepting new guillotine layouts. Check proposed group moves against stationary neighbors, including diagonal clearance and positive-area intersections with zero kerf.
- The V78 example fits on one load without rotating any part. Explicit directions preserve the existing rows at equal load count. For `min_film`, try combinations of load lengths that end before different marks. At equal placed count and load count minimize mark crossings, then occupied length.
- Paired replays use the same dimensions, orientation locks, kerf and trims. Check instance conservation, bounds, intersections, clearances, full cuts and waste per input. Measure elapsed and CPU time separately. External solvers are used only for offline comparison and verification.

### Offcut protection and independent checks

- A 10 mm grid measures visual connectivity before and after placement. Storing only columns and rows where occupancy changes preserves area and shared edges. A local slide in free nesting can use diagonal clearance, rounded outward to the next micron. A full cut still needs the complete gap along its axis.
- The [guillotine-cutting-2d project](https://github.com/nlinker/guillotine-cutting-2d) describes frontiers of attainable dimensions. For a small multiset, combine non-dominated width and height pairs across partitions. With more distinct parts, evaluate cuts across consecutive intervals of a few geometric orderings. A separate dense-pattern search covers some free layouts without a slicing tree.
- The window solver stops as soon as the current branch can only tie a previous winner. It preserves the original first-fit and best-fit precedence. The LNS search can continue exploring a temporarily unsliceable layout while retaining a usable plan with the same sheet count.
- Test data include the BENG, CLASS and A collections from [2DPackLib](https://site.unibo.it/operations-research/en/research/2dpacklib), M. Iori, V. L. de Lima, S. Martello and M. Monaci, *2DPackLib, a two-dimensional cutting and packing library* (2021). Each instance was tested with fixed orientations and with quarter-turns allowed, using zero gap. These suites informed the choice of search profiles.
- The V64 fixture with ten times each quantity fits on 39 sheets in the short and full pattern searches. The regression checks every copy, legal dimensions and pairwise separation. [OR-Tools CP-SAT](https://developers.google.com/optimization/cp/cp_solver) checks selected smaller targets offline. A time limit without an answer leaves a target open. A lower bound for padded rectangles does not cover every arrangement permitted by diagonal clearance.

### Two-sheet placement

- When a nearly full order needs two sheets, keep several ways of filling the first sheet and try an independent frontier for each distinct remainder. One ordering favors contact with exposed edges and the board walls, as in the [contact point rule](https://github.com/juj/RectangleBinPack/blob/master/MaxRectsBinPack.cpp). The score also accounts for buried space and inaccessible gaps.
- After individual sheet improvements, the deep search tests exchanges between pairs of sheets using the same frontiers of cutting trees. It can eliminate a sheet while preserving every instance and the original sequence of stock IDs. A film trial uses the physical long side of the table even when row direction changes.
- If a local slide or reflection splits a useful offcut, retain the accepted placement from before that change. A synthetic test suite starts from known two-sheet cutting trees and shuffles the pieces, varying rotation locks and clearance. It tests recovery of dense patterns independently of the original piece order.

### Diagonal clearance and internal gaps

- For free layouts a part can approach the corner of another part from both axes. With a 100 mm clearance the two perpendicular separations 60 mm and 80 mm are sufficient. A regression checks both the exact fit and a sheet shorter by 0.001 mm. A guillotine layout still needs a full gap along the cutting axis.
- Use this geometry to rebuild a smaller set of sheets or stop a film load before a mark. A rounded-area bound excludes some impossible rebuilds. The padded-rectangle bound alone cannot exclude them all safely.
- Integrate the extra distance between neighboring parts over both axes. This measures internal gaps separately from the real waste area. Moving one piece can reduce these gaps or lengthen shared edges while preserving offcuts and the bounding box.

### Block assignment and feed length

- For dense two-sheet orders, merge parts into blocks that admit through cuts. Keep the nondominated width and height combinations for each block. Test complementary assignments of nine or ten blocks and recover the positions of individual copies. This leaves the contents of the first sheet open during the search.
- For automatic feed at equal load count, compare the offcuts, the connectivity of free space and the feed lengths. Any increase in the internal spacing score must fit within the area of the full-width strip saved by shortening the feed. At the same length the score cannot increase. A separate short pass tries moving one part at a time.

### Exact fill, large sheets and speed

- When padded areas exactly fill one to four sheets, try filling a constrained span of the contour first. Precompute possible sums of remaining sides for short spans. Skip this test for longer spans. Continue the regular search if the trial exhausts its budget. See [Huang and Korf](https://arxiv.org/abs/1402.0557) on reducing the set of possible coordinates.
- The N, T, C and BKW suites from [2DPackLib](https://site.unibo.it/operations-research/en/research/2dpacklib) include sheets with thousands of parts. Check full cuts separately on placements beyond the ordinary search limit. If needed, try another construction with a sequence of through cuts without adding stock. This trial handles up to 4,096 parts.
- Track changes to MaxRects free rectangles while preserving comparison order on ties. For long zero-kerf jobs, index placed edges for faster contact scoring. Compare every insertion against a complete scan in a regression test.
- On automatic vacuum jobs with at most 24 parts, use a short search over a pair of loads. Extending this shortcut to longer jobs increased film consumption. Check load count, mark crossings and feed lengths separately.

### Strip order and bin selection

- Group rectangles by overlapping projections, including the cutting gap. Move the widest rows to the top or the tallest columns to the left. When a group has no separating line, move it intact. On the vacuum table with a fixed direction, reorder only complete rows and parts within their original row at equal inventory and load count. Keep the feed extent and the shared edge length.
- For best-fit assignment compare an upper bound on the candidate's fitness before copying the sheet. With nonnegative penalties, fitness cannot exceed squared utilization. MaxRects allows the full blade width on each axis for the bound. A guillotine split can remove at most two strips. Fall back to the full evaluation outside safe arithmetic limits. Compare both assignment policies against the exhaustive reference, including ties and custom penalties.

- On a fixed sheet, two compact subtrees may give a better rectangular corner even when their combined envelope is unchanged. Check alternative first cuts with independent limits for the subtree table and the number of joins. This pass also runs on small automatic vacuum loads. In film mode protect the offcut connectivity and internal spacing at equal load count, marks and film length.

- On plain GA jobs, smart retry can use another MaxRects construction for a guillotine request. Retain the requested mode throughout. Report the proposal as `maxrects_cut_tree` and validate every sheet before accepting it. The regression test packs four locked parts in one pinwheel on a free sheet and requires two sheets on a saw.

### Choosing a piece, a position and a sheet

- For dense two-sheet orders, score joins by unusable strips and by how closely the new span matches another side or the stock. For paired shapes try one cut pattern twice. If the second piece has reversed dimensions, both copies must allow a turn and each output orientation is relative to its own input.
- [RectangleBinPack](https://github.com/juj/RectangleBinPack/blob/master/MaxRectsBinPack.cpp) searches over pieces and free rectangles at once. In free nesting, score contact against nearby edges and try breaking ties by area. For the saw, compare fits and split each remaining rectangle without merging across an earlier cut.
- [rectpack](https://github.com/secnot/rectpack/blob/master/rectpack/packer.py) compares open bins. Try that policy on longer jobs, using geometric fit or utilization first. The two additional passes stop at fixed work limits and require a complete packing within the target.
- Compare on BENG and CLASS instances with turns enabled and disabled. Use the independent CJCM and MSB instances as another check. Data source — M. Iori, V. L. de Lima, S. Martello and M. Monaci, [2DPackLib](https://site.unibo.it/operations-research/en/research/2dpacklib), 2021.

## V80. Through cuts on densely filled sheets

- A 20-piece case in the CJCM and MSB check from [2DPackLib](https://site.unibo.it/operations-research/en/research/2dpacklib) needed another cut tree. The original ten-block grouping committed to an unsuitable pair too early.
- For a single sheet with 10 to 32 pieces and at least 80% padded utilization, try different groups. One rule considers the match between edges along the cut. Another scores the additional waste and the cost of losing a good neighbor. Each instance retains its own rotation constraints. Apply the same preference to groups assigned across two sheets.
- On higher quality tiers, repeated pieces can also use a table of up to 2,048 combinations of quantities. Unused area within a subtree cannot exceed the slack of the entire sheet. Keep the existing candidate if the search exhausts its budget.
- A separate trial uses 920 orders created by recursively splitting one sheet. Some dimensions are reduced to test nearly matching edges. Rotation permissions and spacing vary. These tests and external instances informed the choice of search rules.

## V81. Nested groups on a single sheet

- A dense free layout can have no full cut. Model four blocks around a centre as a single rectangle and combine such groups with ordinary pairs. The idea of using groups of two and five comes from [An algorithm for hierarchical floorplan design](https://doi.org/10.1109/ICCAD.1989.76996). The search here uses bounded edge matching and subset tables.
- For an exact fit, fixing the centre and the upper left group determines two more side lengths. Find candidates by those lengths. With some slack, compare nearby lengths and debit all holes in the new bounding box. Keep the orientation of every member of the block. When at most eight blocks remain, reuse their slicing subtrees to try five groups together.
- Check 960 generated layouts with known one-sheet free placements, different gaps, rotation restrictions and small reductions in size. The saw needs a separate check. An arrangement that blocks every cut on one sheet may need more material for a saw. If the original saw layout cannot be repaired on the same number of sheets, try one available extra sheet. Keep the input stock limits.
- On a free layout, skip a search branch if the area already occupied by the bounding boxes exceeds the accepted limit and saving a sheet is impossible. Do not apply this bound to repairs, vacuum feed or trials that could reduce the number of sheets.

## V82. Closing a sheet and retaining a continuous strip

- When the lower bound still permits a saving, try to empty the least occupied sheet. [TSpack by Lodi, Martello and Vigo](https://amsacta.unibo.it/id/eprint/2117/1/TSpack.pdf#page=4) selects a piece and a set of other bins. Here we first try one receiving sheet, then two. When the free area is shared between sheets, accepting the incoming part can require an exchange. Test subset areas first, then build cut trees for up to nine parts. Discard all transfers if any part is left over. The search has size limits and a shared work budget.
- At equal count we can retain a more useful remnant. The [glass cutting study](https://www.sciencedirect.com/science/article/pii/S2192440621001180) discusses the value of a large rectangular leftover. Our deep pass tries narrower working widths and heights on lightly loaded sheets. The padded area and previous corner size bound these trials. Compare on the full sheet, keeping its inventory and rotation constraints and protecting the shared edge length.
- Tests include exchanging two strips to admit a third, rollback when the last piece cannot move, repeated sizes and nonconsecutive instance IDs. Exercise both saw and free layouts. Vacuum feed and film billing objectives remain unchanged.

## V83. Unusable strips and choosing a sheet to empty

- For each batch of parts compute the smallest possible width and height over legal orientations. When splitting maximal free rectangles, discard a strip too narrow or too shallow for any part. Recompute the limits after a change of demand even if the number of pieces stayed the same.
- When assembling a subtree, use the narrowest and shortest available roots to charge strips along its bounding box that no other root can occupy. Count the common corner once. For four groups surrounding a centre, also bound the space that has to remain empty in the upper and lower bands. These checks apply only to disjoint rectangular blocks with full clearance.
- The least occupied sheet may contain a single large piece. When that transfer fails, try up to three more sheets, prioritizing those whose largest piece is smaller. A successful reduction can leave another opportunity for a bounded exchange. Each attempt uses a private copy and must move every piece on the target sheet.

## V84. Filtering by side length and two more grouping rules

- For each contour axis, a table of prefix masks indexed by the five most significant bits of the side lengths filters out whole ranges of parts. Both boundary bands stay in the search. Exact comparisons, permitted orientations, selection order and probe charges are unchanged. A regression test covers all 128 bits.
- A dense sheet with positive slack can try two more groupings of up to eight subtrees. One favors narrow blocks and similar edges. The other ranks the extra empty area inside a proposed joint even when the joint leaves a narrow strip at the sheet edge. Both still check the remaining area allowance and the required cut sequence. These trials only run to remove a sheet or complete a partial packing.
- The two rules were checked on two separate sets of 920 jobs known to fit on one sheet, including rotation locks. Compared with the search before adding the two rules, they removed a second sheet in 34 and 26 fast nesting cases and in 37 and 26 fast saw cases.

## V85. Continuous offcuts and two opposite edges of a film band

- A short search can also reserve a continuous offcut along the sheet edge. The limit covers all sheets together, with 128 probes for fast free nesting. The trial preserves the offcut area scores, occupied area limits, common edges, waste connectivity and feed limits. Standard explicit feed keeps its row pattern.
- For `min_film`, the solver tests bands ending at a billing mark. It puts each part against one of two opposite edges. With a fixed crosswise coordinate, it can compute the minimum longitudinal separation from each part already placed. It rounds the missing leg of the clearance up to the nearest 0.001 mm. Interchangeable copies with the same rotation permissions are tried in a single order.
- This allows a load to end exactly at a mark. The measurement includes the starting trim and excludes the trailing gap. A change affects one load, saves at least one mark and shares a limit of 24,000 trials per search window. Tests cover both feed axes and a band that is one micron too short.

## V86. Stopping an expired genetic search

- On a sequence of large `beam` jobs several expired attempts could continue using memory and CPU. The [Tokio documentation](https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html) explains that `abort` can cancel a queued blocking job. An active synchronous worker needs to check for cancellation itself.
- Each attempt has its own stop flag. Checks cover population creation, scoring, breeding, changes of stock size and result extraction. On timeout, the service lets the current individual finish and releases the population before the next attempt. Dropping the waiting request future also sets the flag. Timeout rescue has its own flag.
- Earlier complete candidates remain available. An interrupted population is discarded. Tests cover cancellation and starting a new attempt on the same thread.

## V87. Space checks before building cut trees

- On a crowded sheet, the solver checks every non-dominated width and height pair of a block. Other blocks that cannot fit to either side must share the strips above and below. Their combined minimum area must fit those strips. The same test applies on the other axis.
- Before an exchange between two sheets, the solver checks both subsets. Pieces wider than half a sheet cannot overlap in height. Each axis uses the smallest demand among the orientations permitted for each piece. Two parts exactly half as wide as the sheet can still fit side by side.
- A failed precheck preserves the remaining budget for other receiving sheets. Tests cover exact partitions of rectangular sheets with varying rotation constraints and a case that requires rotating the incoming part.
- The contour search stores piece and parent indices in two 16-bit fields. The beam width is checked before allocation, and pieces are represented by a 128-bit mask. Only selected branches become full placement records. Ordering and dimension checks are unchanged.

## V88. Recovering a rectangular offcut in one piece

- The cutting process determines whether an offcut can be reused. [PackingSolver](https://fontanf.github.io/packingsolver/rectangle.html) offers several leftover shapes, and its [guillotine solver](https://fontanf.github.io/packingsolver/rectangleguillotine.html) represents a final residual in the cut tree. With the same sheet count and parts, FreeCut also protects the total recoverable bottom-right rectangle area across all sheets.
- Each cut along the path to the offcut keeps the right or bottom portion. The first open gap on the chosen axis is sufficient. Restricting an existing cut tree to the remaining parts preserves cuttability. Two paths reaching the same pair of edges leave the same set of parts.
- A single strip at the edge often attains the clear corner bound. Otherwise the solver checks at most `(n + 1)²` pairs of edges. Tests independently add an offcut as a further piece at all candidate pairs of coordinates and verify the resulting cut trees.

## V89. Ordering slender parts

- Equal areas can hide very different lengths. After the usual placement attempts, try ordering by diagonal length, half the harmonic mean of the sides, and area after adding or subtracting a common allowance. Use the smallest padded side as the scale for this priority. Packing dimensions stay unchanged.
- Limit the extra work by counting free-space probes. This pass handles 6 to 64 parts and a target of up to 12 sheets. It uses maximal rectangles for nesting and two guillotine cuts to split each chosen space on a saw. The same acceptance checks apply.
- Once a valid saw layout has been found, try grouping parts into two cuttable sheets even if the original layout required repair. This trial does not use up the budget for an unfinished repair.

## V90. Reachable lengths before another packing attempt

- Try two more alternatives across open sheets within the existing budget. For nesting, order parts by the harmonic mean of their sides. For saw cuts, sort by short side and try a vertical first cut on the fullest sheet that accepts the part.

- On dense jobs of 6 to 32 pieces with a target of 1 to 4 sheets and at most 1/16 of capacity to spare, check reachable lengths along both axes. Include legal rotations. Each axis uses at most 4,096 bits. Rounding both the dimensions and capacity down in the same units preserves every feasible sum.
- Use the unused space that cannot be filled next to a part to raise its weight in this bound. Keep old sums and add the new ones after each increase. This is conservative even with repeated sizes. See the [PackingSolver discussion of conservative scales](https://fontanf.github.io/packingsolver/internals/rectangle/conservative_scales.html) for a related approach. FreeCut uses bit sets and an area check without an external solver.
- When the sum of the minimum transformed areas exceeds capacity, skip searching for fewer sheets under rectangular padding. Keep the cut tree checks, offcut polishing and the separate search with diagonal clearance.
- When joining two rectangular blocks, check only the dimension along the direction of the join. A regression test compares the retained dimensions with an exhaustive cross product for both directions. Another test enumerates every subset and allowed rotation for groups of eight parts.

## V91. Ordering and chained transfers

- If both copies can turn, interchanged width and height can describe the same shape. The contour search may consume such copies in order. A fixed orientation remains part of the shape. Long jobs get another attempt in decreasing area order if the original order fails.
- An extra pass for multi-sheet nested jobs compares choices in a common coordinate system. The previous search keeps priority. Applying the new convention unconditionally cost a sheet on some tight orders.
- On a saw, inserting a part can require moving another part elsewhere. Try chains of transfers for jobs of 12–48 sheets in saw modes and at maximum quality in nested mode. For each small sheet compute bounding boxes of feasible subgroups from the leaves up. Then work backwards from the whole sheet. Each full cut assigns a strip to one group and leaves a rectangle for the remaining parts. Reaching the empty group gives the size of an available slot. A singleton gives the available space if that copy moves out.
- Breadth-first search looks for a chain of replacements ending at a free slot. Each path visits a sheet at most once. Rebuild cut trees on affected sheets only when the entire target sheet is clear. If the budget runs out or a single piece cannot be moved, retain the previous layout.
- [Ejection chains in packing with conflicts](https://luizsatoru.github.io/conteudo/artigos/PAPER%20RENATHA%20JH-PUBLICADO%202018.pdf#page=10) describe the general move. In FreeCut an edge depends on the dimensions of the free rectangle under through-cut constraints. The comparison also covers strip patterns, repacking and column generation in [OpenOptimizer](https://github.com/openoptimizer/openoptimizer/tree/7ab1ec71ae46d4ee26fb36a2b65ae3b0c69c10fe). The service has no runtime dependency on external solvers.

## V92. Packing below the next film charge mark

- After ordinary compaction in `min_film`, consider combinations with the same number of loads and one less mark crossed. Skip alternatives that cannot meet the area bound or fit even when the gap is divided by √2. Limit the search to near misses involving 4–20 parts and 2–6 loads.
- [Sparrow](https://github.com/JeroenGar/sparrow) uses temporary overlaps and penalties to pack shapes in a strip. FreeCut calculates the distance between edges of rectangles. If the separation along one axis falls short of the gap, the Pythagorean theorem gives the minimum distance on the other axis, rounded up to a micrometre.
- At each step try moving parts involved in conflicts. Repeated conflicts incur larger penalties. After a plateau move several parts at once or rebuild the loads. The search is repeatable and shares a limit of 1.75 million probes.
- Only a conflict-free layout that passes a separate check of geometry, orientation and part identity can be returned. Fewer charge marks take priority over physical film length. Measure these quantities separately.

## V93. Larger reusable offcuts on the same number of sheets

- Before reserving an edge strip, check whether the remaining space can hold every part. Also check pairs in small groups. If two parts cannot be stacked in any allowed orientation, the strip must leave enough width for both.
- On sheets with up to 8 parts at fast quality or 10 at balanced quality, explore cut trees for a single part order. Compare first cuts that produce different offcuts even within the same overall dimensions. The budget is shared across the job.
- When all non-square parts can turn, consider rotating the entire group while preserving distances. Move orientation-locked squares without rotating them. Skip this pass for an explicit feed direction.
- On a nearly full sheet also rank block joins by the availability of a matching edge for the next join and the width of the unused strip along the sheet boundary. Try this option when earlier joins failed to eliminate a sheet.

## V94. Saving time on dense series and offcut measurement

- During single-sheet pattern generation, use two bit masks to preselect orientations by width and height. Keep exact size checks, trial order and budget accounting. The last part of a pattern needs no further skyline update.
- Decreasing area order allows an early exit if even an optimistic completion cannot reach the minimum fill.
- When boxes on the grid have a free cell between them even at corners, and no box connects opposite edges, the free space is connected. Paths can go around each obstacle along the adjacent free cells. Otherwise compute four-way connectivity on the compressed grid as before.
- Check the shortcut on examples with corner contact, barriers and different minimum areas. Compare with an independent flood fill on the individual cells.

## V95. Moving parts to save film

- Once `min_film` has selected the loads and paid marks, it can still reduce the physical feed length. Take out a part, close the space, then test putting it back elsewhere, transferring it to another load and exchanging it for a different part.
- At each cross-table coordinate the neighbouring parts define forbidden intervals along the feed axis. A sweep finds the first available position. Use Euclidean clearance at corners, rounding the required distance up to the next micrometre when necessary.
- Try reversing the order across the table, preserving lateral coordinates and sliding towards the left edge. Reversing the order moves positions only. Each part still requires permission to rotate.
- The search covers at most 128 instances and 32 loads. Rebuild loads with up to 32 parts. Each variant has a separate budget and up to six successive improvements. The transfer cannot increase the number of loads or paid marks. If both are equal, require a shorter feed. Keep the current layout if the complete placement check fails.

## V96. Less work for equivalent heuristic trials

- The stock optimizer builds the same starting random stream for each heuristic. It now expands the request seed once per group of trials and copies the original state at every restart. The search order stays the same.
- When the service needs placements only and has a single stock type, the dimensions, grain and price of every bin are fixed. Compare the ordered placements before converting a repeated construction into output vectors. Compare every public part field. External identifiers may repeat or be absent.
- Keep the order of the first-fit and best-fit constructions and the fitness distinction for incomplete results. The reference tests include a finite stock, rotation locks, repeated identifiers and an insufficient number of sheets.

## V97. Reusing the space left by a part

- Try moving a part after closing the gap left by its removal. Compare positions on the original sheet and on other sheets. Try larger parts on the lightly filled sheets first. A transfer can empty the source sheet.
- For free nesting use the rounded corner clearance to reject loads that cannot accommodate the part by area. Guillotine candidates keep a full straight gap and must admit through cuts.
- At equal sheet count the usual limits on envelopes, useful corners, leading-sheet fill, fragmentation and recoverable material still apply. Automatic vacuum feed also keeps the sorted lengths of individual loads from increasing.
- Use up to five rounds on each axis in Max and one short pass in Balanced. Sheet Fast and explicit vacuum directions skip this step. Automatic vacuum feed has its own two-round allowance.

## V98. Assigning blocks to loads of different lengths

- For 9 to 40 parts on 2 to 6 sheets, try one fewer sheet. In `min_film` also try saving one mark by assigning parts to loads with different feed limits.
- Only consider targets with at least 90% utilization by gap-padded rectangles. Screen out impossible combinations using capacity bounds before building the cutting trees.
- Combine nearby sizes into blocks and keep the undominated envelopes for each subset. Work from the shortest load to the longest and give the last load all remaining blocks. The result must satisfy the original acceptance checks.
- Use up to eleven blocks in Max and nine in Balanced or standard vacuum mode. Skip this step for sheet Fast.

## V99. Storage for consecutive contour searches

- Reuse the two state buffers, candidate list and scratch space for through cuts within a single call. Start each trial with a new root. Only the live prefix of each buffer participates in the next expansion.
- For batches of one to three moves, select the next move directly using the same comparison. A test checks both positions and remaining effort after interrupted trials and changes in search width.

## V100. A second attempt near a film mark

- After the first pass and local transfers, allow one more attempt if 3 to 5 loads hold at least four pieces each on average, with at most 20 pieces in total. Keep the existing layout unless the attempt saves at least one mark without adding loads.
- Start with a more even split of the marks and try feed limits within four gaps of the total feed in use. When orientation is fixed, remove a small group containing a conflicting part, then insert the whole group again. With a choice of orientation, vary the deterministic starting sequence and restart earlier on a plateau.
- Bound this extra attempt at 1.15 million position checks with fixed orientations and 2.7 million with a choice of orientation. Every accepted placement still has to pass the integer clearance test.

## V101. Repeating a cutting pattern

- With 6 to 192 parts on 2 to 32 sheets or loads, look for a common factor from 2 to 8 in the shape counts. Keep fixed and rotatable pieces in separate groups. Two rotatable parts can have their dimensions in opposite order.
- Try up to two reduced orders with 3 to 48 parts each. Assign the original instance and orientation to each copy before checking the expanded solution against the starting layout and available inventory.
- Require a sheet saving in sheet mode and a load saving on a standard vacuum table. For `min_film` never add loads or paid marks. At equal counts the feed must be shorter.

## V102. Avoiding identical constructions

- Two sorting rules can place the same part IDs in the same order. In the main search, remember the last order and sheet limit for each pair of fit and split rules. With lookahead one and at most 16 parts, each ID needs just four bits.
- Advance the random sequence and debit the original number of probes even when skipping a duplicate. The test compares budgets, random state and all omitted placements with an uncached search. Other search phases use independent part sets and do not share this history.

## V103. Matching edges across alternative cutting trees

- After the three groupings in V98 fail, keep several ways of joining the same parts. Index groups by their touching edge and join only disjoint sets. Rank each new level by internal waste, giving priority to groups that can already fill a load. The second Max pass narrows the allowed mismatch between touching edges.
- For each eligible combination of load lengths, try up to 30,000 pairs in standard vacuum and Balanced, or two passes of 85,000 and 100,000 pairs in Max. Retain at most 150 or 420 trees per level respectively. Match complete trees to instances and loads with at most 25,000 visits per level, starting with the part that appears in the fewest trees. A search that stops without a cover leaves the previous result available.
- The regression test uses distinct short and long loads, both directions, identical copies with fixed orientation and one instance that must turn. It checks full cuts and one placement per original instance.

## V104. Matching on fixed sheets and variable feed lengths

- Max uses the common width and height of ordinary sheets to rank partial trees. A span close to a full side can outweigh up to two percentage points of relative loss. Try three edge tolerances, each with a limit of 125,000 pairs, up to 500 shapes per level and 12 parts per tree.
- The film search has varying target lengths. Rank trees by relative loss alone and keep the two passes from V103. The standard vacuum, Fast and Balanced limits stay unchanged.
- A synthetic regression case packs 22 mixed-orientation parts on two sheets. Check the original dimensions, fixed rotations, all copy IDs and a full cutting order separately on both sheets.
