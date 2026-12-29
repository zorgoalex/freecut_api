# Freecut Practical Settings Guide

This guide separates Freecut settings into two groups:

- practical settings that are useful in a real production API;
- research settings that are useful for hypothesis testing, parameter sweeps, benchmark scripts, and visual analysis, but should not be regular production defaults.

## Short Summary

For normal practical use, the client usually needs to control only:

- `kerf_mm`;
- `spacing_mm`;
- `trim_mm`;
- `objective`;
- `layout_mode`;
- `time_limit_ms`;
- `restarts`;
- `include_svg`;
- `seed`, when reproducibility is required;
- `group_shift`, when post-process compaction of peripheral part groups is required.

The following settings should be treated as advanced or research-only by default:

- `ga_override`;
- manual `zone_penalties`;
- `seed_offsets`;
- `portfolio`;
- `beam`;
- `alns`;
- `partition`.

## Kerf vs Spacing

`kerf_mm` and `spacing_mm` both contribute to the distance between parts, but they mean different things.

```text
effective_gap_mm = kerf_mm + spacing_mm
```

### kerf_mm

`kerf_mm` is the physical width of the cut. It is the material removed by the tool.

Examples:

- a 3.2 mm saw blade;
- a 6.0 mm router bit;
- a laser cut with an effective 0.2 mm width.

If two parts are adjacent and the cut goes between them, the tool needs physical space. That space does not belong to either part; it becomes removed material.

Practical rule:

```json
"kerf_mm": 3.2
```

Set this to the real saw-blade width, router-bit diameter, or effective laser/plasma cut width.

### spacing_mm

`spacing_mm` is additional process clearance beyond tool width.

It is not the physical tool width. It represents extra distance required by the manufacturing process.

Reasons to use spacing:

- prevent parts from touching;
- account for chips, vibration, backlash, clamps, or material instability;
- leave tabs or bridges;
- leave a safety margin for the operator;
- reduce risk of damaging the neighboring part edge.

Practical rule:

```json
"spacing_mm": 0.0
```

when no extra clearance is required.

```json
"spacing_mm": 1.0
```

for a small process margin.

```json
"spacing_mm": 3.0
```

when the material or machine requires a noticeable extra gap.

### Examples

Saw blade 3.2 mm, no extra margin:

```json
{
  "kerf_mm": 3.2,
  "spacing_mm": 0.0
}
```

Router bit 6 mm with 1 mm process margin:

```json
{
  "kerf_mm": 6.0,
  "spacing_mm": 1.0
}
```

Laser cut 0.2 mm, parts can be placed very close:

```json
{
  "kerf_mm": 0.2,
  "spacing_mm": 0.0
}
```

The final gap between neighboring parts is:

```text
kerf_mm + spacing_mm
```

Example:

```json
{
  "kerf_mm": 3.2,
  "spacing_mm": 1.0
}
```

Effective gap: `4.2 mm`.

### Practical Values

For CNC routing:

```json
{
  "kerf_mm": 6.0,
  "spacing_mm": 0.5
}
```

or:

```json
{
  "kerf_mm": 6.0,
  "spacing_mm": 1.0
}
```

For panel saw cutting:

```json
{
  "kerf_mm": 3.2,
  "spacing_mm": 0.0
}
```

or:

```json
{
  "kerf_mm": 3.2,
  "spacing_mm": 0.5
}
```

For laser cutting:

```json
{
  "kerf_mm": 0.1,
  "spacing_mm": 0.0
}
```

or:

```json
{
  "kerf_mm": 0.2,
  "spacing_mm": 0.0
}
```

If unsure, avoid inflating both values at once. Overstating `kerf_mm + spacing_mm` reduces packing density.

## Recommended Production Default

This profile is suitable for a working API where speed, stability, and predictable behavior matter.

```json
{
  "params": {
    "kerf_mm": 2.0,
    "spacing_mm": 1.0,
    "trim_mm": {
      "left": 0.0,
      "right": 0.0,
      "top": 0.0,
      "bottom": 0.0
    },
    "objective": "min_waste",
    "layout_mode": "guillotine",
    "time_limit_ms": 2000,
    "restarts": 10,
    "sla_profile": "balanced",
    "ga_profile": "balanced",
    "include_svg": true,
    "retry_strategy": "smart"
  }
}
```

Rationale:

- `layout_mode: "guillotine"` is a safer default for production workflows where cut feasibility matters.
- `objective: "min_waste"` usually matches the goal of minimizing leftover material.
- `time_limit_ms: 2000` and `restarts: 10` provide a reasonable quality/time balance.
- `retry_strategy: "smart"` is useful in a real API: the service can run a recovery attempt if the first result is poor or incomplete.
- `include_svg: true` is useful for auditing. High-throughput integrations may set it to `false`.

## Production Quality Profile

Use this when the layout is more difficult and a higher response time is acceptable.

```json
{
  "params": {
    "objective": "min_waste",
    "layout_mode": "guillotine",
    "time_limit_ms": 4000,
    "restarts": 8,
    "sla_profile": "balanced",
    "ga_profile": "quality",
    "include_svg": true,
    "retry_strategy": "smart"
  }
}
```

Use it for:

- expensive material;
- jobs with many parts;
- cases where layout quality matters more than response time;
- layouts that will be reviewed by an operator.

Do not use it as the only global default for all requests, because it increases response time.

## Engine Selection: GA vs Heuristic

`engine: "ga"` (default) runs the genetic optimizer inside the request time
budget. On small and medium jobs it usually beats pure construction.

`engine: "heuristic"` skips GA restarts. Both engines can refine the final
placements. Mixed stock sizes are refined in separate groups of sheets.
For small mixed orders the solver also checks whether the same parts
can use cheaper combinations of available sheet sizes by area. Use
`min_waste` when two small sheets are preferable to one large sheet
with more waste. Use `min_sheets` to minimize sheet changes first.
The search tries different orders and legal orientations. At equal sheet count it
prefers compact layouts with usable corner offcuts. Compare the same job
and limits before choosing an engine. See the [selection rules](API_SPEC.md#final-layout-selection).

Use `nested` when the tool can move around the edges of a part. In a
dense layout four groups can surround a fifth, leaving no straight
cut across the sheet. Use `guillotine` for a saw. If an initial layout
cannot be cut, repair may consume a spare sheet. Set `stock.qty` to a
positive quantity for a finite supply. A missing quantity or zero
means unlimited stock. Check the sequence of cuts before machining.

Practical large-job profile:

```json
{
  "params": {
    "engine": "heuristic",
    "cut_quality": "max",
    "time_limit_ms": 3000,
    "objective": "min_waste",
    "layout_mode": "guillotine"
  }
}
```

`cut_quality` tiers (heuristic path only):

- Use `"fast"` for previews and quick estimates.
- Use `"balanced"` to try consolidating under-filled sheets.
- Use `"max"` to add LNS and a wider placement search. This is most useful
  when saving a sheet matters more than preview latency. The search budget
  and final geometry checks are separate, so allow time for both.

Rules of thumb:

- keep `engine: "ga"` for small/medium jobs where the GA has time to converge;
- switch to `engine: "heuristic"` + `cut_quality: "balanced"|"max"` when jobs
  are large (hundreds of instances) or when GA runs keep hitting the time
  budget (`timeout_reason` in `summary`);
- `cut_quality` is ignored for `engine: "ga"` — do not combine them expecting
  extra post-processing;
- explicit `consolidate`/`lns` objects are research-level overrides; prefer
  the `cut_quality` tier.

### Comparing layouts on repeat orders

Keep the active stock, trim, allowed orientations and gap identical. Check
the number and identity of placed copies first. For the same parts on
identical stock, saving one sheet removes exactly one usable sheet area
from the reported waste. At equal sheet count the amount of waste stays
constant. Look for a larger rectangular offcut, fewer separate pieces of
scrap and tighter occupied bounds.

Large orders with many repeats can benefit from the pattern search even
in `fast`. Use `max` for difficult mixes or when a single additional
sheet matters. A free nesting can arrange parts around a center gap that
prevents a full cut. Use `guillotine` for a saw and check the proposed
cut sequence in the machine software. FreeCut returns placement geometry.

If you need a reusable strip on a lightly loaded sheet, start with
`fast`. Use `cut_quality: "max"` on the heuristic engine for more
trials at reduced working widths and heights. Each trial keeps the
original sheet size, trim and cutting gap. Check the actual width
and length of the offcut against the next job.

## Practical Group Shift Settings

`group_shift` is a post-process that moves peripheral groups of parts toward the main dense group. This is the mechanism studied in V29-V33 and later re-evaluated using contact/anchor metrics.

Recommended practical profile:

```json
{
  "params": {
    "group_shift": {
      "enabled": true,
      "min_shift_mm": 5.0,
      "max_passes": 4
    }
  }
}
```

These values match the effective V29-V33 mode:

- `min_shift_mm: 5.0` filters out tiny movements that do not matter visually;
- `max_passes: 4` is usually enough to move several groups, not just one part;
- `debug_artifacts` is not enabled, so the response does not become unnecessarily large.

Minimal equivalent:

```json
{
  "params": {
    "group_shift": {}
  }
}
```

When the `group_shift` object is present, current defaults are:

- `enabled = true`;
- `min_shift_mm = 5.0`;
- `max_passes = 4`;
- `debug_artifacts = false`.

## Group Shift For Visual Audit

When you need to see exactly what moved, enable debug SVG artifacts:

```json
{
  "params": {
    "include_svg": true,
    "retry_strategy": "disabled",
    "group_shift": {
      "enabled": true,
      "debug_artifacts": true,
      "min_shift_mm": 5.0,
      "max_passes": 4
    }
  }
}
```

The response will include:

- `artifacts.svg`: final layout after group shift;
- `artifacts.group_shift_before_svg`: layout before group shift;
- `artifacts.group_shift_diff_svg`: visual diff of the shifts.

For honest before/after comparison, prefer:

```json
"retry_strategy": "disabled"
```

and set a fixed:

```json
"seed": 12345
```

This compares the same initial layout before and after the post-process, instead of comparing two different stochastic attempts.

## Stronger Group Shift

If you need more aggressive compaction of peripheral groups:

```json
{
  "params": {
    "group_shift": {
      "enabled": true,
      "min_shift_mm": 3.0,
      "max_passes": 6
    }
  }
}
```

Use this carefully:

- `min_shift_mm: 3.0` allows more small moves;
- `max_passes: 6` allows more accepted shifts;
- the layout may look more compact, but zone metrics can sometimes get worse.

For production default, prefer:

```json
{
  "min_shift_mm": 5.0,
  "max_passes": 4
}
```

## Practical Profile With Group Shift

Good working payload for normal use:

```json
{
  "units": "mm",
  "params": {
    "kerf_mm": 2.0,
    "spacing_mm": 1.0,
    "trim_mm": {
      "left": 0.0,
      "right": 0.0,
      "top": 0.0,
      "bottom": 0.0
    },
    "objective": "min_waste",
    "layout_mode": "guillotine",
    "time_limit_ms": 3000,
    "restarts": 3,
    "sla_profile": "balanced",
    "ga_profile": "balanced",
    "include_svg": true,
    "retry_strategy": "smart",
    "group_shift": {
      "enabled": true,
      "min_shift_mm": 5.0,
      "max_passes": 4
    }
  },
  "stock": [],
  "items": []
}
```

`stock` and `items` must be filled with real sheet and part data.

## When To Enable Group Shift

Enable it when:

- the SVG shows narrow corridors between the main group and edge parts;
- a more compact cluster and a more coherent remnant are important;
- an operator reviews the SVG;
- compactness matters, not only formal waste percentage.

Do not enable it blindly when:

- the layout is already compact and has no visible internal corridors;
- every millisecond of response time matters;
- the downstream system is not prepared for post-processed coordinates;
- you need strict baseline stability for benchmarking.

## Profile Pool In Practice

`profile_pool` runs several `zone_penalty` variants and selects a winner. It can improve layout quality, but it increases compute time.

Moderate practical version for difficult jobs:

```json
{
  "params": {
    "profile_pool": {
      "enabled": true,
      "preset": "balanced_quality",
      "max_lead_drop_pp": 0.8
    }
  }
}
```

Use it for:

- difficult orders;
- cases where the basic result visually fragments the remnant;
- workflows where 4-10 second responses are acceptable;
- expensive materials.

Do not make it the default for every request:

- profile pool multiplies internal runs;
- `seed_offsets` can increase runtime sharply;
- without visual review, a mathematically acceptable result can still be visually questionable.

## Profile Pool + Group Shift

For maximum quality at a higher runtime cost:

```json
{
  "params": {
    "time_limit_ms": 4000,
    "restarts": 5,
    "objective": "min_waste",
    "layout_mode": "guillotine",
    "retry_strategy": "disabled",
    "include_svg": true,
    "profile_pool": {
      "enabled": true,
      "zone_penalties": [0.2, 0.3, 0.4, 0.5, 0.6, 0.8],
      "fill_penalty": 0.1,
      "max_lead_drop_pp": 0.8,
      "seed_offsets": [1, 2, 3, 5, 7, 8, 13, 21],
      "rescue_when_zones_gt": 5
    },
    "group_shift": {
      "enabled": true,
      "min_shift_mm": 5.0,
      "max_passes": 4
    }
  }
}
```

This is not a production default. It is a quality/research mode.

Results from V52/V53:

- `seed_offsets` can find a 4-sheet layout where the basic pool produced 5 sheets;
- `group_shift` can improve visual compactness;
- without an additional acceptance guard, `group_shift` can sometimes worsen zone counts.

Use this mode for difficult layouts, but inspect SVG and telemetry.

## Research-Only Settings

The following settings should not be exposed to normal users as standard controls.

### ga_override

```json
{
  "ga_override": {
    "epochs": 180,
    "breed_factor": 0.55,
    "survival_factor": 0.7,
    "top_k_candidates": 12,
    "zone_penalty": 0.4,
    "fill_penalty": 0.1
  }
}
```

Use only for:

- benchmarks;
- parameter tuning;
- regression research;
- comparing hypotheses.

For working API usage, prefer `ga_profile`.

### Manual zone_penalties

```json
{
  "profile_pool": {
    "zone_penalties": [0.2, 0.3, 0.4, 0.5, 0.6, 0.8]
  }
}
```

This is a research-level setting. For production, prefer:

```json
{
  "profile_pool": {
    "preset": "balanced_quality"
  }
}
```

### seed_offsets

```json
{
  "profile_pool": {
    "seed_offsets": [1, 2, 3, 5, 7, 8, 13, 21]
  }
}
```

Useful for research and expensive quality mode, but not as a normal default. Each offset multiplies candidate runs.

### debug_artifacts

```json
{
  "group_shift": {
    "debug_artifacts": true
  }
}
```

Useful for visual audit and development. In production, keep it `false` because it increases response size.

### portfolio, beam, alns

These modes are useful for experiments and alternative orchestration strategies.

Normal API clients should start with:

```text
POST /v1/optimize
```

not:

```text
POST /v1/optimize/beam
POST /v1/optimize/alns
```

### partition

`partition` can be useful for dense-first layout experiments, but it should not be a default until there is a stable case-selection policy.

## Vacuum Table Profile

Use `layout_mode: "vacuum_table"` for vacuum press/table jobs where the goal is a compact left-anchored group of parts with the required kerf clearance.

Recommended payload shape:

```json
{
  "params": {
    "layout_mode": "vacuum_table",
    "vacuum": { "direction": "optimal" },
    "kerf_mm": 80.0,
    "spacing_mm": 0.0,
    "include_svg": true
  }
}
```

Practical notes:

- expose this as a separate "Vacuum table" workflow/profile in UI;
- use exactly one stock entry for the table size;
- represent roll film in portrait/feed coordinates: fixed film width in
  `stock.width_mm`, available feed length in `stock.height_mm`;
- keep `direction: "optimal"` unless the operator explicitly needs the raw
  `width_mm` or `height_mm` axis;
- `optimal` detects the shorter original stock axis (before trim) as the
  physical table width, so portrait and legacy landscape payloads behave
  consistently;
- the dedicated planner fills rows across that physical width before consuming
  more film length, then packs whole rows into table loads; if its bounded
  search cannot improve safely, it uses the same-axis legacy layout;
- the dedicated width-first planner is used only for `direction: "optimal"`;
  explicit `direction: "width"` and `"height"` use the raw API axes.
  At equal load count and with the same parts, `standard` may reorder
  whole rows and the parts within each row. When a full 2D layout can
  save a load or place more copies within the stock limit, it can replace
  those rows while keeping the chosen axis;
- do not expose GA, profile-pool, or group-shift controls for this profile, because the vacuum path bypasses those search modes;
- interpret `kerf_mm + spacing_mm` as the minimum clearance between neighboring parts; extra slack should move outside the main part cluster, primarily to the right/bottom.

For `vacuum.algorithm = "min_film"`, compare the number of loads, paid
marks and total feed separately. Moving one piece to a different load
may shorten the material consumed even when the bill stays the same.
Conversely, saving a mark can justify a longer feed.

## What To Show In A UI

Do not expose every internal parameter in a normal user interface.

Show:

- `layout_mode`: guillotine / nested / vacuum table;
- `objective`: minimum waste / minimum sheets;
- quality level: fast / balanced / quality;
- checkbox: compact peripheral part groups;
- checkbox: include SVG;
- optional seed for reproducibility.

Do not show to normal users:

- `ga_override`;
- `zone_penalties`;
- `fill_penalty`;
- `seed_offsets`;
- `rescue_when_zones_gt`;
- `beam_width`;
- `alns.temperature_*`;
- `reaction_factor`;
- `partition.sheet_budget_ms`.

## Mapping UI Quality Levels To API

### Fast

```json
{
  "time_limit_ms": 1000,
  "restarts": 4,
  "sla_profile": "fast",
  "ga_profile": "fast",
  "retry_strategy": "smart"
}
```

### Balanced

```json
{
  "time_limit_ms": 2000,
  "restarts": 10,
  "sla_profile": "balanced",
  "ga_profile": "balanced",
  "retry_strategy": "smart"
}
```

### Quality

```json
{
  "time_limit_ms": 4000,
  "restarts": 8,
  "sla_profile": "balanced",
  "ga_profile": "quality",
  "retry_strategy": "smart",
  "profile_pool": {
    "enabled": true,
    "preset": "balanced_quality",
    "max_lead_drop_pp": 0.8
  }
}
```

### Quality + Group Compaction

```json
{
  "time_limit_ms": 4000,
  "restarts": 8,
  "sla_profile": "balanced",
  "ga_profile": "quality",
  "retry_strategy": "smart",
  "profile_pool": {
    "enabled": true,
    "preset": "balanced_quality",
    "max_lead_drop_pp": 0.8
  },
  "group_shift": {
    "enabled": true,
    "min_shift_mm": 5.0,
    "max_passes": 4
  }
}
```

## Recommended Defaults For Integration

Single practical default:

```json
{
  "objective": "min_waste",
  "layout_mode": "guillotine",
  "time_limit_ms": 2000,
  "restarts": 10,
  "sla_profile": "balanced",
  "ga_profile": "balanced",
  "include_svg": true,
  "retry_strategy": "smart"
}
```

Single practical quality default with group shift:

```json
{
  "objective": "min_waste",
  "layout_mode": "guillotine",
  "time_limit_ms": 3000,
  "restarts": 3,
  "sla_profile": "balanced",
  "ga_profile": "balanced",
  "include_svg": true,
  "retry_strategy": "smart",
  "group_shift": {
    "enabled": true,
    "min_shift_mm": 5.0,
    "max_passes": 4
  }
}
```

Research preset for searching high-quality layouts:

```json
{
  "objective": "min_waste",
  "layout_mode": "guillotine",
  "time_limit_ms": 4000,
  "restarts": 5,
  "include_svg": true,
  "retry_strategy": "disabled",
  "profile_pool": {
    "enabled": true,
    "zone_penalties": [0.2, 0.3, 0.4, 0.5, 0.6, 0.8],
    "fill_penalty": 0.1,
    "max_lead_drop_pp": 0.8,
    "seed_offsets": [1, 2, 3, 5, 7, 8, 13, 21],
    "rescue_when_zones_gt": 5
  },
  "group_shift": {
    "enabled": true,
    "debug_artifacts": true,
    "min_shift_mm": 5.0,
    "max_passes": 4
  }
}
```

## Operational Rules

1. For production, start with simple settings and inspect SVG.
2. Enable `group_shift` when visual gaps between edge groups and the main group matter.
3. Enable `debug_artifacts` only for analysis.
4. Use a fixed `seed` when comparing layouts.
5. Use `retry_strategy: "disabled"` for exact before/after benchmarks.
6. Use `retry_strategy: "smart"` for real user-facing APIs.
7. Do not expose raw GA and profile-pool internals to ordinary users.
8. Keep `profile_pool.seed_offsets` for expensive quality mode or research.
9. Treat `waste_percent` as necessary but not sufficient; inspect SVG for important jobs.
10. For group-shift quality, inspect `summary.group_shift.contact_gain_mm`, `moves_applied`, and before/diff SVG.
11. Match placed and unplaced copies by `(item_id, instance)`. Repeated rows of an ID continue the same sequence, starting at 1 for the first row.
12. Allow time for the optimizer to finish work already in progress after cancellation. A running worker retains its concurrency slot until it exits.
