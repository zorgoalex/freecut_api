# Freecut API Specification

This document describes the current Freecut HTTP API.

Freecut is a service for 2D rectangular sheet-cut optimization. It accepts stock sheets, rectangular parts, and cutting parameters, then returns sheet layouts, placement coordinates, optimization telemetry, and optional SVG visualization.

All dimensions are provided and returned in millimeters.

## Base URL

Default local URL:

```text
http://localhost:8088
```

The port is configured with the `PORT` environment variable.

## Service Endpoints

### GET /health/live

Liveness probe.

Response `200 text/plain`:

```text
ok
```

### GET /health/ready

Readiness probe.

Response `200 text/plain`:

```text
ok
```

### GET /version

The running binary reports its full Cargo package version, including any
SemVer build metadata. This identifies the engine available for new requests.
It does not identify which version produced a previously saved layout.

Response `200 application/json`:

```json
{
  "service": "freecut",
  "version": "0.2.0+20261228.1"
}
```

### GET /docs

Swagger UI.

### GET /openapi.json

OpenAPI JSON schema.

## Optimization Endpoints

All optimization endpoints accept the same `OptimizeRequest` JSON payload.

### POST /v1/optimize

Main optimization endpoint.

It supports:

- `layout_mode: "guillotine"`, `"nested"`, or `"vacuum_table"`;
- multi-start GA optimization;
- optional `profile_pool`;
- optional `partition`;
- optional `group_shift`;
- optional smart retry.

### POST /v1/optimize/beam

Beam-search orchestration endpoint. It uses the same request schema. Beam settings are passed in `params.beam`.

### POST /v1/optimize/alns

ALNS/LNS orchestration endpoint. It uses the same request schema. ALNS settings are passed in `params.alns`.

## Headers

Request:

```http
Content-Type: application/json
```

Response:

```http
Content-Type: application/json
```

## OptimizeRequest

Basic request shape:

```json
{
  "units": "mm",
  "params": {
    "kerf_mm": 2.0,
    "spacing_mm": 1.0,
    "trim_mm": {
      "left": 10.0,
      "right": 10.0,
      "top": 10.0,
      "bottom": 10.0
    },
    "time_limit_ms": 2000,
    "restarts": 10,
    "objective": "min_waste",
    "seed": 12345,
    "layout_mode": "guillotine",
    "include_svg": true
  },
  "stock": [
    {
      "id": "sheet-2800x2070",
      "width_mm": 2070.0,
      "height_mm": 2800.0,
      "qty": 0
    }
  ],
  "items": [
    {
      "id": "part-a",
      "width_mm": 700.0,
      "height_mm": 980.0,
      "qty": 2,
      "rotation": "allow_90",
      "pattern_direction": "none"
    }
  ]
}
```

### Top-Level Fields

| Field | Type | Required | Description |
|---|---:|---:|---|
| `units` | string | yes | Only `"mm"` is supported. |
| `params` | object | yes | Optimization parameters. |
| `stock` | array | yes | Available stock sheet types. Must contain at least one entry. |
| `items` | array | yes | Parts to place. Must contain at least one entry. |

## params

### Required params

| Field | Type | Required | Valid values | Description |
|---|---:|---:|---|---|
| `kerf_mm` | number | yes | `>= 0` | Physical cutting width / tool width. |
| `spacing_mm` | number | yes | `>= 0` | Additional clearance beyond kerf. |
| `trim_mm` | object | yes | all values `>= 0` | Unusable sheet margins. |
| `objective` | string | yes | `"min_waste"`, `"min_sheets"` | Optimization objective. |

The effective spacing between neighboring parts is:

```text
effective_gap_mm = kerf_mm + spacing_mm
```

### Optional params

| Field | Type | Default | Valid values | Description |
|---|---:|---:|---|---|
| `time_limit_ms` | integer | `DEFAULT_TIME_LIMIT_MS`, default env value `2000` | `>= 100` | Search budget. Post-processing and response generation take additional time. |
| `restarts` | integer | `DEFAULT_RESTARTS`, default env value `10` | `>= 1` | Requested multi-start restarts. The service may reduce effective restarts based on budget. |
| `seed` | integer | generated from current time | `u64` | Deterministic seed for reproducible layouts. |
| `layout_mode` | string | `"guillotine"` | `"guillotine"`, `"nested"`, `"vacuum_table"` | Layout/cutting mode. |
| `vacuum` | object | omitted | see below | Vacuum-table profile settings; used only with `layout_mode: "vacuum_table"`. |
| `engine` | string | `"ga"` | `"ga"`, `"heuristic"` | Solver engine. Both engines can refine the winning placements. |
| `cut_quality` | string | omitted | `"fast"`, `"balanced"`, `"max"` | Placement effort and consolidation/LNS defaults for the heuristic engine. Ignored for `engine: "ga"`. |
| `sla_profile` | string | `"balanced"` | `"fast"`, `"balanced"`, `"quality"` | Restart-budget profile for `/v1/optimize`. |
| `ga_profile` | string | `"balanced"` | `"fast"`, `"balanced"`, `"quality"` | GA internal profile. |
| `include_svg` | boolean | `true` | `true`, `false` | Include `artifacts.svg` in the response. |
| `retry_strategy` | string | `"smart"` | `"disabled"`, `"smart"` | Fault-aware retries retain the original layout mode, including the default guillotine mode. |
| `max_retry_attempts` | integer | `3` | `>= 1`; values below 1 are clamped to 1 | Total attempts including the first attempt when retry is smart. |
| `ga_override` | object | omitted | see below | Advanced GA tuning. |
| `profile_pool` | object | omitted | see below | Multi-profile zone/remnant-aware selection. |
| `portfolio` | object | omitted | see below | Portfolio orchestration. |
| `beam` | object | omitted | see below | Beam-search orchestration. |
| `alns` | object | omitted | see below | ALNS/LNS orchestration. |
| `partition` | object | omitted | see below | Dense-first peeling/partition mode. |
| `group_shift` | object | omitted | see below | Post-process group compaction. |
| `consolidate` | object | omitted | see below | Post-process consolidation of under-full sheets (heuristic path). |
| `lns` | object | omitted | see below | Anytime Large-Neighborhood-Search polish (heuristic path). |

## Kerf vs Spacing

`kerf_mm` is the physical width of the cut. It is the material removed by the tool: saw blade, router bit, laser beam, plasma cut, etc.

`spacing_mm` is extra process clearance beyond the tool width. It can represent safety clearance, tabs, clamping tolerance, vibration allowance, or edge-quality margin.

Example:

```json
{
  "kerf_mm": 6.0,
  "spacing_mm": 1.0
}
```

The effective gap between adjacent parts is `7.0 mm`.

## trim_mm

```json
{
  "left": 10.0,
  "right": 10.0,
  "top": 10.0,
  "bottom": 10.0
}
```

All values must be `>= 0`.

For every stock sheet:

```text
usable_width = stock.width_mm - trim_mm.left - trim_mm.right
usable_height = stock.height_mm - trim_mm.top - trim_mm.bottom
```

Both usable dimensions must be `> 0`.

## stock[]

```json
{
  "id": "sheet-2800x2070",
  "width_mm": 2070.0,
  "height_mm": 2800.0,
  "qty": 20
}
```

| Field | Type | Required | Valid values | Description |
|---|---:|---:|---|---|
| `id` | string | yes | unique inside `stock` | Business id / material id. |
| `width_mm` | number | yes | `> 0` | Full sheet width. |
| `height_mm` | number | yes | `> 0` | Full sheet height. |
| `qty` | integer/null | no | `>= 0` | Available sheet quantity. If omitted or `0`, stock is treated as unlimited. |

`stock` limits:

- must not be empty;
- ids must be unique;
- maximum stock types: `50`.

## items[]

```json
{
  "id": "side-panel",
  "width_mm": 500.0,
  "height_mm": 800.0,
  "qty": 4,
  "rotation": "allow_90",
  "pattern_direction": "none"
}
```

| Field | Type | Required | Valid values | Description |
|---|---:|---:|---|---|
| `id` | string | yes | any string | Business id of the part. |
| `width_mm` | number | yes | `> 0` | Part width. |
| `height_mm` | number | yes | `> 0` | Part height. |
| `qty` | integer | yes | `>= 1` | Quantity of this part. |
| `rotation` | string | yes | `"forbid"`, `"allow_90"` | Whether 90-degree rotation is allowed. |
| `pattern_direction` | string | yes | `"none"`, `"along_width"`, `"along_height"` | Grain/pattern direction. |

Total item instances default limit is `MAX_INSTANCES=5000`.

Instance numbers start at 1 for each item ID. If an ID occurs in multiple
rows, its numbering continues in input order across those rows, including
oversized and unplaced copies. Each copy keeps the dimensions and rotation
rules of its own row. The pair `(item_id, instance)` identifies one copy
across placements and unplaced items.

Oversized parts are not rejected at request-validation level. They may be returned in `unplaced_items`.

## Enums

### objective

Values:

- `"min_waste"`: minimize total waste area.
- `"min_sheets"`: minimize number of sheets first.

### layout_mode

Values:

- `"guillotine"`: guillotine-style cuts.
- `"nested"`: nested rectangular placement mode.
- `"vacuum_table"`: single-stock vacuum-table profile. It builds a compact left/top-anchored cluster while preserving the effective kerf gap. It bypasses GA/restarts/profile-pool scoring and is intended for SketchCut-style vacuum press/table jobs.

## vacuum

Used only when `params.layout_mode = "vacuum_table"`.

```json
{
  "direction": "optimal"
}
```

| Field | Type | Default | Valid values | Description |
|---|---:|---:|---|---|
| `direction` | string | `"optimal"` | `"optimal"`, `"width"`, `"height"` | Row direction for the vacuum table. `optimal` uses the dedicated width-first planner: it treats the shorter original stock axis (before trim) as the physical table width, fills that axis first, and only then consumes table/film length. Explicit `width` and `height` keep the legacy directional planners on their raw API axes. |
| `algorithm` | string | `"standard"` | `"standard"`, `"min_film"` | Plan selection. `standard` compares the shelf and nested plans by placed parts, table loads and feed. `min_film` keeps the standard pick as the incumbent and also runs a multi-order bottom-left search; a plan replaces the incumbent only when it places more parts, uses fewer loads, or with equal loads passes fewer film marks (800 and 1800 mm from the start of the long stock side, trim included) or occupies less total length along that side. The deterministic bottom-left step skips duplicate orderings, is disabled above 256 parts, and is capped at 4,000 orders and 40,000,000 clearance checks. |

Vacuum-table mode requires exactly one `stock` entry. `stock.qty` limits how many table loads may be emitted; omitted or `0` means unlimited table loads. `kerf_mm + spacing_mm` is treated as the minimum clearance between neighboring parts. Remaining slack is pushed to the right/bottom side instead of being distributed as internal corridors.

For roll-film workflows, portrait/feed coordinates remain recommended:
`width_mm` is the fixed table/film width and `height_mm` is the available feed
length. Legacy landscape requests are also supported: `optimal` detects the
shorter original stock axis as the same physical width. Trim changes the usable
spans but never flips that axis. The width-first planner builds rows globally,
packs complete rows into table loads, and accepts the result only when it does
not place fewer parts or use more loads than the same-axis legacy fallback.
Advanced work is capped at 2,000,000 fit probes; the legacy baseline and
homogeneous row enumeration each have independent 25,000,000-check caps.

Example vacuum-table request:

```json
{
  "units": "mm",
  "stock": [
    { "id": "vacuum_2800x1050", "width_mm": 2800.0, "height_mm": 1050.0, "qty": 1 }
  ],
  "items": [
    { "id": "mdf", "width_mm": 600.0, "height_mm": 300.0, "qty": 11, "rotation": "allow_90", "pattern_direction": "none" }
  ],
  "params": {
    "kerf_mm": 80.0,
    "spacing_mm": 0.0,
    "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
    "objective": "min_waste",
    "layout_mode": "vacuum_table",
    "vacuum": { "direction": "optimal" },
    "include_svg": true
  }
}
```

### engine

Values:

- `"ga"` (default): genetic optimizer with multi-start restarts.
- `"heuristic"` starts with first-fit and best-fit constructions ordered by
  decreasing part area. It skips genetic restarts.

### cut_quality

For the heuristic engine this sets the final search effort and the defaults
for sheet consolidation and large neighborhood search (LNS). Explicit
`consolidate` and `lns` objects override those individual steps. The GA uses
its own restart profiles and the deep final search.

- `"fast"` (default) tries a small set of placements.
- `"balanced"` also consolidates under-filled sheets and explores more orders.
- `"max"` adds LNS (up to 4,000 iterations by default) and a deeper search.
  The default LNS window has up to six sheets in `nested` and four in
  `guillotine`. Without per-window GA, the solver can skip equivalent
  repacks while the current layout is unchanged.

### Final layout selection

The standard, beam and ALNS endpoints refine the selected result after
retries and profile selection. Successful dense-first partitions stay frozen.
For ordinary sheets a search window covers up to 512 instances on a
single stock size. For larger orders or mixed stock dimensions, the solver
works on at most 12 disjoint windows of whole sheets, each with a single
stock ID. A sheet with more than 512 parts normally stays intact. If such a
sheet lacks a guillotine cut tree, a separate bounded construction can
retry up to 4,096 parts at once without changing stock or adding sheets.
It skips the full search and the geometric scoring stages. The vacuum pass
handles up to 256 instances. Each window requires sheet dimensions,
margins and clearances on the 0.001 mm grid. Padded sheet spans can be
up to 100 m. Ordinary parts use the same rounding to 0.001 mm as the
initial sheet solver. Vacuum parts must already be on the grid.
An ineligible window keeps its original layout.
The instance limits count participating parts, including pending copies
when attempting a recovery. Oversized rows do not consume search slots.

On orders with different sheet dimensions, up to 8 stock entries and
up to 96 non-oversized copies, a final pass can also reassign whole
layouts to compatible stock IDs within their quantities. It considers
the current layouts and at most one complete construction per distinct
size. For each grouping it matches the sheets to the least total usable
area, checking trim, clearance and the requested cut mode. An active
profile pool keeps its own selection rules and skips this pass.
The volume of material and the number of sheets can favor different
assignments. With the same parts, `min_waste` prefers less waste, then
fewer sheets. `min_sheets` puts sheet count first. A smart retry also
respects this ordering before comparing utilization. In small mixed
orders the first attempt can be refined alongside the retry winner
because reassignment may reverse the ranking.

Recovering pending copies must stay within the existing sheet count
and stock quantities. Waste is measured after deducting the area of
the parts actually placed in each alternative. For example, a larger
sheet holding both parts exactly can replace one smaller sheet holding
only one part. When a complete assignment is unavailable, the solver
can also fill gaps with individual pending copies without moving the
other parts on those sheets.

The search has separate operation limits. A request can take longer than
`time_limit_ms` or the portfolio deadline. The new trials use a fixed
order. Timed GA and LNS stages can still stop at different iterations.

On a GA slice timeout, the service signals the active worker and
discards its unfinished population. It waits for the worker to stop
before reusing the search slot. Finishing an individual layout and
releasing the population can take time beyond the slice itself.
The best complete layout from earlier stages remains available.

For long orders the solver builds dense single-sheet patterns. Repeated
patterns consume distinct copies of each item. A short search on a large
order tries up to three rounds of weight correction. A deeper search and
cut-tree repair can use up to eight rounds. For small jobs the solver
can keep several alternative contours or compare several ways of splitting
a sequence of parts into cuttable blocks. When the padded parts fill one
to four sheets exactly, the search can also try filling the tightest
open span first. This trial handles 4 to 128 instances and has its own
operation limit. It verifies the cut sequence on each completed
guillotine sheet.

On jobs with 6 to 64 parts and a target of at most 12 sheets, a final
set of bounded trials varies the priority of narrow pieces. It uses
diagonal length, the harmonic mean of the sides and changes to the area
ranking. These rules only affect the order of placement. They do not
change the clearance, stock size, trim or orientation constraints.

On tightly packed orders with 6 to 32 pieces, a bounded subset-sum
calculation checks whether the padded dimensions can fit on fewer
sheets. It considers the legal orientations of every piece. Ruling out
a smaller padded layout still allows cut tree repair, offcut improvement
and diagonal clearance where applicable.

For 10 to 32 pieces covering 80% to 100% of one padded sheet, the
solver can build a cut tree from groups
of parts. One trial favors nearly matching edges. Another counts the
extra waste introduced by the next joint and favors blocks that have
few good alternatives. Two more trials on an unfinished single sheet
with positive slack favor narrow groups or measure only the extra
empty area inside each proposed joint. A group can still turn if its
members permit it.
On a crowded sheet, a block may force several other blocks to fit
entirely above or below it. The solver checks the combined minimum
area of those blocks against the available strips. It also checks
the strips to either side before trying to join the remaining trees.

On higher quality tiers, the solver can also try a quantity table of
up to 2,048 states. Each tree fits the entire requested subset.
This additional search runs early only when it can reduce the number
of sheets or complete a partial packing and the target is very full.
Otherwise it runs if the earlier methods leave the target unresolved.

When reducing a free layout to one sheet, the solver can also place
four blocks around a fifth. Each block can in turn contain several
pieces. Even a square block keeps the orientation restrictions of its
contents. This search considers 5 to 38 pieces at 90% or higher padded
utilization and up to 96 for a perfect fill. It is available for
`nested` and, after cheaper trials, for vacuum loads. It is disabled
for saw layouts because the five groups can block every full cut.

When targeting two sheets, the solver can first combine parts into
cuttable blocks. For 9 to 52 pieces covering at least five sixths of the
two padded sheets, it tests complementary assignments of up to nine
blocks. When every shape occurs in pairs, the solver can also build a
single cut tree and assign separate copies to the two sheets. Another
grouping favors spans close to a part or sheet dimension and accounts
for strips too narrow to reuse. The next trial accounts for the cost
of losing a good match. A later pass can retain up to ten blocks.

On 2 to 6 sheets with 9 to 40 parts, a final pass can also assign
blocks to several sheets at once. For `min_film` each load can have a
different length limit. This pass only tries to save a sheet or a
paid mark at 90% to 100% fill by the padded rectangles. It tries
three groupings, each with a budget of 350,000 operations. Max retains
up to eleven blocks, Balanced and standard vacuum up to nine. Sheet
Fast skips this pass. If the three groupings fail, the solver can keep
alternative cutting trees that join similar edges. For each combination
of load lengths it examines at most 30,000 pairs for standard vacuum
and Balanced, or 85,000 and 100,000 in two passes for `min_film`.
On fixed-size sheets Max tries three edge tolerances at up to 125,000
pairs each, favoring a full span. The search accepts only disjoint trees
covering all original instances. The limits on diagonal clearance do
not change.

For 6 to 192 parts on 2 to 32 sheets or loads with repeating sets of
parts, another pass tries up to two reduced orders of 3 to 48 parts.
It can repeat one cutting pattern two to eight times. The expanded
layout must use fewer sheets or standard loads. In `min_film` the
load count and the number of marks may not increase, and at equal
counts the total feed must decrease. Part IDs, instance numbers and
rotation permissions are checked after expanding the pattern.

The solver can also restart a narrow contour search for a different set of parts on
the last sheet. With automatic vacuum feed and at most 24 parts,
the solver uses a smaller two-load search here. The deeper search
can exchange parts between pairs of sheets after improving each
sheet separately. These trials stop at fixed limits on the pair size,
number of pairs and operations. If a sheet becomes unnecessary, the
remaining sheets use the original stock ID and index sequence up to the
new count.

For a target of at least two ordinary sheets the solver has two more
options if the previous constructions fall short. With 14 to 128
instances it can choose the next part and its position together, scoring
shared edges in free nesting or the remaining strips for a saw. With
24 to 192 instances it can compare the fit on all open sheets before
opening another one. The two searches have separate operation limits
and discard incomplete proposals.

The search considers alternative orders and orientations, including exact
matches in free rectangles. It may add previously unplaced `qty_limit`
instances if every placed instance can be retained within the same stock
limit in a single window. Independent windows keep their original sets of
parts. The single-format windows preserve stock IDs and index prefixes, rotation
restrictions, the usable rectangle after trim, and the original oversized
classification. For ordinary sheets the existing initial size check includes the effective gap.
A vacuum table requires the gap only between parts. Edge contact is legal
at zero gap. Overlapping interiors are always invalid.

With the same instances and identical stock dimensions, fewer sheets means
less waste for both objectives. At equal sheet count the final search
protects the following measures on valid ordinary sheet layouts.

- Total area of the bounding boxes around the placed parts, smaller is better.
- Total bottom-right rectangular offcut area, both before and after allowing
  for a future cutting gap, and the largest single physical corner offcut.
- In guillotine mode, the sum of the largest bottom-right rectangles
  that can each be separated in one piece using full cuts with the gap.
- Mean utilization excluding the least-filled sheet when several are in use.

A clear rectangle can still straddle a required saw cut. For a cuttable
sheet, the solver follows the possible paths to the offcut in a cut tree.
At each step it can remove the first group on the left or at the top
that a through cut can separate. It reuses results for equal pairs of
edges. This comparison does not change the shape of the API response.

For these equal-count comparisons on ordinary sheets the solver also
checks offcut connectivity on a 10 mm grid without expanding the parts
for kerf. It ignores regions smaller than 50 cells and uses shared edges
to determine connectivity. It does not increase the number of regions,
the sum of their areas outside each sheet's largest region, or the area
of enclosed pockets. The separate `summary.remnant` telemetry retains its
original grid and thresholds.

The same check limits extra space between parts. On each horizontal
line the solver subtracts the part widths and the required gaps from the
span between the outermost parts. It integrates the remainder over the
sheet, then repeats vertically. The two directions can count the same
opening twice. This score measures spacing and is separate from waste
area. A deep search can try relocating one part within a sheet. At equal
scores it favors more shared edge length and less space between parts.

On sheets with 2 to 48 parts, the solver can also move strips as units.
It groups overlapping projections, reorders the strips by depth and
repeats on the other axis inside each strip. Groups without a dividing
line keep their internal positions. This step keeps the parts on each
sheet, their orientations and at least the previous shared edge length.
The deep search can then reconsider the first cut on a single sheet
with up to 40 parts. It evaluates alternative pairs of compact subtrees.
Two trees with the same overall width and height can expose very
different corners. Automatic vacuum feed uses this step only for
loads with up to eight parts.

On ordinary sheets the solver first tries to empty the least occupied
sheet. If that fails, it can try up to three more sheets, ranked by
the area of their largest piece, smallest first. Each attempt starts
from the same layout. The solver tries the pieces of the target sheet
in decreasing area order. For each one it
can rebuild a receiving sheet or exchange parts between two sheets,
with at most nine pieces in the exchange including the incoming piece.
Before building trees it checks both subsets by area and by the
height needed for pieces wider than half the sheet. It applies the
same test on the other axis. A failed check leaves the remaining
search budget available for other receiving sheets.
All transfers must succeed. This step targets a uniform stock size,
20 to 192 pieces on 5 to 48 sheets and at most five pieces per sheet
on average. It runs only if a smaller padded layout is still possible
according to the lower bound. If a construction has already saved a
sheet, the solver can try this exchange once on the shorter layout.

The solver can reserve a continuous offcut along either edge. On
sheets with 3 to 32 pieces and less than 84% padded coverage it
tries reduced working dimensions. Each candidate keeps all pieces
on their original sheets. The solver checks the score, remaining
offcuts and clearances against the original sheet. The trial shares
one work limit across all sheets in a search window. The fast,
balanced and maximum limits are 128, 256 and 48,000 probes for
free nesting and 512, 2,000 and 48,000 for a saw. Automatic vacuum
feed uses 2,000, explicit standard feed skips this step and
`min_film` uses 8,000.

After these operations the solver can move individual parts within
and between sheets on jobs with up to 128 pieces and 32 sheets.
It closes the space on a source sheet with up to 32 pieces, keeping
the other parts in their original orientations. Max tries both axes
with up to 60,000 probes and five rounds per axis. Balanced allows
one round of 1,500 probes. Sheet Fast skips these moves. Automatic
standard vacuum feed allows two rounds sharing 4,500 probes and
preserves the sorted load lengths at equal load count.

On `nested` and vacuum jobs a separate construction can use diagonal
clearance. It measures the shortest distance between physical rectangles
and rounds the required separation outwards to 0.001 mm. A lower bound
computed using rectangles padded by the full gap applies only to the
padded search.

On a load with 3 to 12 pieces, `min_film` can also try placing
parts along two opposite edges of a shorter band. It tests both
axes, sharing up to 24,000 placement trials across the loads.
This construction has to remove a paid mark. It measures the end
of the physical part including the starting trim, excluding the gap
at the far edge. An end exactly on a mark incurs no extra charge.

After the mark search, `min_film` can move a part within a load,
transfer it to another load or exchange two parts. It tries three ways
to close the free space, each with a budget of 180,000 probes and up to
six successive moves. This pass considers 2 to 128 instances on up to
32 loads and changes only loads containing at most 32 parts. It cannot
increase the load count or the number of paid marks. When both counts
stay the same it must shorten the total physical feed along the long axis.

For jobs with a positive gap, 4 to 20 parts and 2 to 6 loads,
`min_film` can also repair conflicting placements near the next
cheaper mark. It tests feed totals within two gaps of the incumbent,
using at most 1,750,000 position checks. After local transfers a second
attempt is possible with 3 or more loads and an average of at least
4 pieces per load. It searches within four gaps, with up to 1,150,000
checks for fixed orientations or 2,700,000 if a part has two fitting
orientations. Both attempts require fewer marks without adding loads.

New guillotine layouts must admit recursive full-width or full-height cuts
with the requested gap. Restoring a missing cut sequence has priority over
secondary offcut metrics. If the original placement has no cut sequence
and repairs at the original sheet count fail, the solver can try one
additional sheet of the same size within the stated stock quantities.
This last attempt is limited to uniform sheet sizes and up to 4,096
instances. Profile-pool winners keep their lead-utilization and rescue
guards. If no acceptable repair is found, the previous geometry remains
in the response. The API returns placements only. Verify a cutting
sequence before sending a layout to a saw.

On plain GA requests, smart retry may use MaxRects to propose a
different guillotine layout. The retry strategy is reported as
`maxrects_cut_tree`. The attempt can win only after all sheets pass the
recursive cut check for the original request. The layout mode stays
`guillotine`, including when the caller uses the default mode.

Vacuum tables use their own criteria. With the same parts, explicit
`standard` directions retain the row membership and feed length unless a
load can be saved. Reordering whole rows and the parts within each row
can leave a larger corner offcut. The selected axis stays fixed.
Automatic direction also permits a more compact plan at equal load count
if no feed extent increases in sorted order. With the same inventory and
load count it also checks offcut connectivity and tries individual moves.
An increase in the internal spacing score must fit within the area of
the full-width strip saved by shortening the feed. At equal feed length,
the score cannot increase. The `min_film` comparison ranks
load count, film marks, then total length on the original long axis. A
shorter or cheaper film plan can change the shape of the remaining offcut.
When the marks and the length are both unchanged, the final pass also
protects the connectivity of the offcuts and the internal spacing score.

### rotation

Values:

- `"forbid"`
- `"allow_90"`

### pattern_direction

Values:

- `"none"`
- `"along_width"`
- `"along_height"`

### sla_profile

Values:

- `"fast"`: fewer/longer attempts.
- `"balanced"`: default compromise.
- `"quality"`: allows more search diversity.

### ga_profile

Values:

- `"fast"`
- `"balanced"`
- `"quality"`

## ga_override

Advanced GA tuning.

```json
{
  "epochs": 100,
  "breed_factor": 0.5,
  "survival_factor": 0.6,
  "top_k_candidates": 6,
  "zone_penalty": 0.3,
  "fill_penalty": 0.1
}
```

| Field | Type | Valid values | Description |
|---|---:|---|---|
| `epochs` | integer | `1..=2000` | Number of GA epochs. |
| `breed_factor` | number | finite, `(0, 1]` | Breed factor. |
| `survival_factor` | number | finite, `[0, 1]` | Survival factor. |
| `top_k_candidates` | integer | `1..=64` | Candidate pool size for business scorer. |
| `zone_penalty` | number | finite, `[0, 1]` | Waste-region penalty for GA fitness. |
| `fill_penalty` | number | finite, `[0, 1]` | Largest-waste-component fill penalty. |

## profile_pool

Multi-profile orchestration. It evaluates multiple `zone_penalty` profiles and selects a winner by sheet count, visual waste regions, cut-gap waste regions, lead utilization, and group-shift telemetry.

Research-quality example:

```json
{
  "enabled": true,
  "zone_penalties": [0.2, 0.3, 0.4, 0.5, 0.6, 0.8],
  "fill_penalty": 0.1,
  "max_lead_drop_pp": 0.8,
  "seed_offsets": [1, 2, 3, 5, 7, 8, 13, 21],
  "rescue_when_zones_gt": 5
}
```

Fields:

| Field | Type | Default | Valid values | Description |
|---|---:|---:|---|---|
| `enabled` | boolean | `true` when object is present | boolean | Enable profile pool. |
| `preset` | string | omitted | `"cheap"`, `"balanced_quality"`, `"aggressive"` | Named preset. Explicit fields override preset values. |
| `zone_penalties` | number[] | `[0.2, 0.3, 0.4, 0.5]` or preset default | length `1..=8`, values `[0,1]` | Main zone-penalty profiles. |
| `rescue_zone_penalties` | number[] | preset-dependent / empty | length `1..=8`, values `[0,1]` | Extra profiles for rescue stage. |
| `fill_penalty` | number | `ga_override.fill_penalty` or `0.1` | `[0,1]` | Fill penalty shared by profiles. |
| `max_lead_drop_pp` | number | `0.8` | `[0,10]` | Max allowed lead-utilization drop in winner selection. |
| `seed_offsets` | integer[] | empty | length `1..=8`, positive values | Extra seeds for adaptive rescue. |
| `rescue_when_zones_gt` | integer | `5` when seed offsets exist | `u32` | Trigger rescue if provisional winner has too many waste regions. |
| `rescue_when_max_corner_below_mm2` | number | omitted | finite, `>= 0` | Trigger rescue if largest reusable corner is too small. |
| `rescue_accept_min_max_corner_mm2` | number | omitted | finite, `>= 0` | Reject rescue candidates with too-small reusable corner. |

Preset values:

- `"cheap"`: smaller, cheaper profile pool.
- `"balanced_quality"`: balanced delayed rescue with reusable-corner guard.
- `"aggressive"`: always evaluates a broader pool.

## group_shift

Post-process compaction that shifts peripheral side groups toward a denser anchor cluster after optimization.

```json
{
  "enabled": true,
  "debug_artifacts": true,
  "min_shift_mm": 5.0,
  "max_passes": 4
}
```

Fields:

| Field | Type | Default | Valid values | Description |
|---|---:|---:|---|---|
| `enabled` | boolean | `true` when object is present | boolean | Enable group-shift postprocess. |
| `debug_artifacts` | boolean | `false` | boolean | Include before/diff SVG artifacts. |
| `min_shift_mm` | number | `5.0` | finite, `>= 0` | Ignore smaller moves. |
| `max_passes` | integer | `4` | `1..=16` | Maximum accepted shifts. |

When enabled, telemetry appears in `summary.group_shift`.

## partition

Dense-first peeling/partition mode.

```json
{
  "enabled": true,
  "sheet_budget_ms": 1000
}
```

| Field | Type | Default | Description |
|---|---:|---:|---|
| `enabled` | boolean | `true` when object is present | Enable partition mode. |
| `sheet_budget_ms` | integer | `time_limit_ms / planned_sheet_count` | Budget per peeling iteration. |

## consolidate

Post-process that consolidates under-full sheets (V59). It pools the parts of
the K least-full sheets and tries to repack them into K-1 sheets; on success
the sheet count drops by one. Iterates until no window improves or the pass
budget is exhausted. Runs on the `engine: "heuristic"` path; usually enabled
via `cut_quality` rather than directly.

```json
{
  "enabled": true,
  "max_window": 3,
  "max_passes": 8,
  "window_ga_ms": 0
}
```

| Field | Type | Default | Valid values | Description |
|---|---:|---:|---|---|
| `enabled` | boolean | `true` when object is present | boolean | Enable consolidation. |
| `max_window` | integer | `3` | clamped to `2..=6` | Largest window of least-full sheets pooled per attempt. |
| `max_passes` | integer | `8` | `>= 1` | Maximum full passes; each saved sheet restarts the scan. |
| `window_ga_ms` | integer | `0` | `>= 0` | Per-window GA budget (ms) when FFD cannot hit the target; `0` = FFD only. |

When enabled, telemetry appears in `summary.consolidate`.

## lns

Anytime Large-Neighborhood-Search polish (V61). Runs after consolidation on
the `engine: "heuristic"` path. Each iteration destroys a stochastic window of
sheets (always including the emptiest) and repacks it; strictly-fewer-sheet
repacks are accepted, and equal-sheet repacks are accepted when they
concentrate free area onto one sheet. Deadline-bounded by `time_limit_ms`.
On guillotine jobs the solver retains the latest cuttable layout for
the current sheet count. A same-count move after a long pause in
progress can also preserve a checkpoint. At the end of the search,
the checkpoint can win if its reusable corner area is larger and the
total area of its occupied envelopes is smaller. Saving a sheet clears
both retained layouts.
Use `cut_quality: "max"` to enable LNS with the standard settings.

```json
{
  "enabled": true,
  "max_iters": 2000,
  "max_window": 4,
  "window_ga_ms": 0
}
```

| Field | Type | Default | Valid values | Description |
|---|---:|---:|---|---|
| `enabled` | boolean | `true` when object is present | boolean | Enable the LNS polish. |
| `max_iters` | integer | `2000` | clamped to `1..=200000` | Maximum destroy/repair iterations (the deadline usually binds first). |
| `max_window` | integer | `4` | clamped to `2..=8` | Largest destroy window (sheets pooled per iteration). |
| `window_ga_ms` | integer | `0` | `>= 0` | Per-window GA budget (ms); same semantics as `consolidate.window_ga_ms`. |

LNS has no separate telemetry block; accepted moves are reflected in the final
layout (and in `summary.consolidate` when consolidation also ran).

## portfolio

Anytime portfolio orchestration.

```json
{
  "enabled": true,
  "deadline_ms": 4000,
  "candidate_count": 4
}
```

| Field | Type | Default | Valid values |
|---|---:|---:|---|
| `enabled` | boolean | `true` when object is present | boolean |
| `deadline_ms` | integer | `time_limit_ms` | `>= 100` |
| `candidate_count` | integer | `4` | `1..=16` |

## beam

Beam search settings, primarily for `POST /v1/optimize/beam`.

```json
{
  "enabled": true,
  "deadline_ms": 4000,
  "beam_width": 2,
  "beam_depth": 2,
  "branch_factor": 2
}
```

| Field | Type | Default | Valid values |
|---|---:|---:|---|
| `enabled` | boolean | `true` when object is present | boolean |
| `deadline_ms` | integer | `time_limit_ms` | `>= 100` |
| `beam_width` | integer | `2` | `1..=8` |
| `beam_depth` | integer | `2` | `1..=8` |
| `branch_factor` | integer | `2` | `1..=8` |

## alns

ALNS/LNS settings, primarily for `POST /v1/optimize/alns`.

```json
{
  "enabled": true,
  "deadline_ms": 6000,
  "iterations": 24,
  "segment_size": 6,
  "temperature_start": 1.0,
  "temperature_end": 0.12,
  "reaction_factor": 0.3
}
```

| Field | Type | Default | Valid values |
|---|---:|---:|---|
| `enabled` | boolean | `true` when object is present | boolean |
| `deadline_ms` | integer | `time_limit_ms` | `>= 100` |
| `iterations` | integer | `24` | `1..=512` |
| `segment_size` | integer | `6` | `1..=64` |
| `temperature_start` | number | `1.0` | finite, `> 0` |
| `temperature_end` | number | `0.12` | finite, `> 0`, `<= temperature_start` |
| `reaction_factor` | number | `0.3` | finite, `(0,1]` |

## Full Recommended Payload

This is a practical high-quality payload for current research scenarios.

```json
{
  "units": "mm",
  "params": {
    "kerf_mm": 2.0,
    "spacing_mm": 4.5,
    "trim_mm": {
      "left": 0.0,
      "right": 0.0,
      "top": 0.0,
      "bottom": 0.0
    },
    "time_limit_ms": 4000,
    "restarts": 5,
    "objective": "min_waste",
    "seed": 13,
    "layout_mode": "guillotine",
    "sla_profile": "balanced",
    "ga_profile": "balanced",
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
  },
  "stock": [
    {
      "id": "mdf-2800x2070",
      "width_mm": 2070.0,
      "height_mm": 2800.0,
      "qty": 0
    }
  ],
  "items": [
    {
      "id": "panel-a",
      "width_mm": 700.0,
      "height_mm": 980.0,
      "qty": 2,
      "rotation": "allow_90",
      "pattern_direction": "none"
    },
    {
      "id": "core-a",
      "width_mm": 950.0,
      "height_mm": 1400.0,
      "qty": 2,
      "rotation": "allow_90",
      "pattern_direction": "none"
    }
  ]
}
```

## OptimizeResponse

Successful response:

```json
{
  "status": "ok",
  "summary": {
    "objective": "min_waste",
    "used_stock_count": 4,
    "total_waste_area_mm2": 123456.0,
    "waste_percent": 12.34,
    "time_ms": 842,
    "restarts_used": 5,
    "restarts_requested": 5,
    "used_seed": 13,
    "layout_mode": "guillotine"
  },
  "solutions": [],
  "unplaced_items": [],
  "artifacts": {
    "svg": "<svg .../>"
  }
}
```

### summary

| Field | Type | Description |
|---|---:|---|
| `objective` | string | Actual objective. |
| `used_stock_count` | integer | Number of sheets used. |
| `total_waste_area_mm2` | number | Total unused area. |
| `waste_percent` | number | Waste percentage. |
| `time_ms` | integer | Total service-side optimization time. |
| `restarts_used` | integer | Actual restarts executed. |
| `restarts_requested` | integer | Requested/default restarts before budget adjustment. |
| `used_seed` | integer | Seed used for result. |
| `layout_mode` | string | Actual layout mode. |
| `timeout_reason` | string/null | Present only on partial/timeout-related outcomes. |
| `restart_policy` | object/null | Present for standard restart telemetry. |
| `portfolio` | object/null | Present when portfolio is used. |
| `beam` | object/null | Present when beam is used. |
| `alns` | object/null | Present when ALNS is used. |
| `candidate_selection` | object/null | Candidate scoring telemetry. A winning refinement sets `source` to `placement_refinement`. |
| `profile_pool` | object/null | Present when profile pool is enabled. |
| `retry` | object/null | Present when smart retry performed recovery attempts. |
| `partition` | object/null | Present when partition mode is enabled. |
| `group_shift` | object/null | Present when group shift is enabled. |
| `consolidate` | object/null | Present when sheet consolidation ran (`consolidate` or `cut_quality`). Includes `sheets_before`, `sheets_after`, `sheets_saved`, `windows_tried`, `windows_accepted`, `passes`, `time_ms`. |
| `remnant` | object/null | Visual-remnant connectivity telemetry. Present only when `include_svg=true`. |
| `vacuum` | object/null | Present when `layout_mode` is `"vacuum_table"`. Includes chosen direction, strategy, coverage, clearance, and first-sheet used bbox. |

### solutions[]

Each entry is one used sheet.

```json
{
  "stock_id": "mdf-2800x2070",
  "index": 0,
  "width_mm": 2070.0,
  "height_mm": 2800.0,
  "trim_mm": {
    "left": 0.0,
    "right": 0.0,
    "top": 0.0,
    "bottom": 0.0
  },
  "placements": []
}
```

| Field | Type | Description |
|---|---:|---|
| `stock_id` | string | Source stock id. |
| `index` | integer | Sheet index in output. |
| `width_mm` | number | Full sheet width. |
| `height_mm` | number | Full sheet height. |
| `trim_mm` | object | Trim used for this sheet. |
| `placements` | array | Parts placed on this sheet. |

### placements[]

```json
{
  "item_id": "panel-a",
  "instance": 1,
  "x_mm": 0.0,
  "y_mm": 0.0,
  "width_mm": 700.0,
  "height_mm": 980.0,
  "rotated": false,
  "pattern_direction": "none"
}
```

Coordinates use the top-left of the usable area after trim as origin.

| Field | Type | Description |
|---|---:|---|
| `item_id` | string | Input item id. |
| `instance` | integer | Instance number for this item. |
| `x_mm` | number | X coordinate in usable sheet area. |
| `y_mm` | number | Y coordinate in usable sheet area. |
| `width_mm` | number | Placed width. May differ from input width if rotated. |
| `height_mm` | number | Placed height. May differ from input height if rotated. |
| `rotated` | boolean | Whether part was rotated 90 degrees. |
| `pattern_direction` | string | Pattern direction copied to result. |

### unplaced_items[]

Present when some items could not be placed.

```json
{
  "item_id": "too-large",
  "instance": 1,
  "width_mm": 3000.0,
  "height_mm": 3000.0,
  "reason": "oversized"
}
```

Known reasons:

- `"oversized"`;
- `"qty_limit"`.

### artifacts

```json
{
  "svg": "<svg .../>",
  "group_shift_before_svg": "<svg .../>",
  "group_shift_diff_svg": "<svg .../>"
}
```

Fields:

- `svg`: final layout SVG. Present when `params.include_svg=true`.
- `group_shift_before_svg`: optional before-state SVG when `group_shift.debug_artifacts=true`.
- `group_shift_diff_svg`: optional diff SVG when `group_shift.debug_artifacts=true`.

When a refinement wins, `summary.candidate_selection.winner_*`, sheet and
waste totals, offcut metrics and enabled SVG artifacts describe the emitted
layout. Candidate counters count distinct constructions scored and the
accepted final replacement. Restart, consolidation, portfolio and retry
counters describe the stages that produced the starting layout.

## profile_pool telemetry

When `params.profile_pool.enabled=true`, response may include:

```json
{
  "preset": "balanced_quality",
  "profiles_requested": [0.2, 0.3, 0.4, 0.5],
  "rescue_zone_penalties_requested": [0.4],
  "candidates_total": 54,
  "candidates_completed": 54,
  "candidates_timed_out": 0,
  "candidates_failed": 0,
  "rescue_candidates_rejected_by_guard": 0,
  "seed_offsets_requested": [1, 2, 3, 5, 7, 8, 13, 21],
  "seed_offsets_used": [1, 2, 3, 5, 7, 8, 13, 21],
  "rescue_zone_penalties_used": [],
  "rescue_triggered": true,
  "rescue_when_zones_gt": 5,
  "rescue_when_max_corner_below_mm2": 300000.0,
  "rescue_accept_min_max_corner_mm2": 300000.0,
  "winner_seed": 26,
  "winner_zone_penalty": 0.5,
  "winner_visual_waste_regions": 9,
  "winner_waste_regions": 7,
  "winner_lead_util_pct": 92.5,
  "winner_max_corner_mm2": 450000.0,
  "winner_group_shift_opportunity_after_mm2": 0.0,
  "winner_group_shift_opportunity_delta_mm2": 197960.0,
  "winner_group_shift_contact_gain_mm": 1293.5,
  "max_lead_drop_pp": 0.8
}
```

Important fields:

- `winner_visual_waste_regions`: waste regions without part inflation; closer to visual review.
- `winner_waste_regions`: waste regions with kerf+spacing inflation.
- `winner_group_shift_contact_gain_mm`: contact-gain signal from group shift, useful for compactness evaluation.
- `rescue_triggered`: whether seed/profile rescue was used.

## group_shift telemetry

When `params.group_shift.enabled=true`, response may include:

```json
{
  "enabled": true,
  "time_ms": 0,
  "moves_applied": 4,
  "parts_moved": 6,
  "passes_run": 4,
  "corridor_closed_area_mm2": 248360.0,
  "contact_gain_mm": 1293.5,
  "corridor_opportunity_before_mm2": 248360.0,
  "corridor_opportunity_after_mm2": 0.0,
  "corridor_opportunity_delta_mm2": 197960.0,
  "max_shift_mm": 120.0
}
```

Important fields:

- `moves_applied`: accepted group shifts.
- `parts_moved`: total moved parts.
- `contact_gain_mm`: additional edge contact created toward anchor clusters.
- `corridor_closed_area_mm2`: closed/shifted corridor area.
- `corridor_opportunity_after_mm2`: remaining detected group-shift opportunity.

## remnant telemetry

When `params.include_svg=true`, `summary.remnant` measures how reusable the
offcut is (V72). Each used sheet's usable area is rasterized on a coarse grid
and the empty cells are flood-filled into connected regions. Unlike waste
percent this measures *connectivity*: one big reusable offcut scores better
than many staircase notches of the same total area. Skipped on the
latency-sensitive `include_svg=false` path.

```json
{
  "grid_mm": 20.0,
  "free_fragments": 3,
  "largest_free_mm2": 812000.0,
  "largest_free_frac": 0.78,
  "mean_sheet_largest_free_frac": 0.84
}
```

| Field | Type | Description |
|---|---:|---|
| `grid_mm` | number | Raster grid step in mm (square cells). |
| `free_fragments` | integer | Total connected empty regions across all used sheets. Lower is better. |
| `largest_free_mm2` | number | Area of the single largest connected empty region — the biggest reusable remnant. |
| `largest_free_frac` | number | `largest_free_mm2` as a fraction of total empty area (0..1). |
| `mean_sheet_largest_free_frac` | number | Mean per-sheet largest-free-region fraction. |

Placement coordinates are usable-area-relative, and the remnant grid is built
in the same coordinate space; trim only reduces the usable dimensions.

## vacuum telemetry

When `params.layout_mode = "vacuum_table"`, `summary.vacuum` is present:

```json
{
  "chosen_direction": "width",
  "strategy": "homogeneous",
  "placed_count": 11,
  "unplaced_count": 0,
  "coverage_ratio": 0.673469,
  "min_clearance_mm": 116.666667,
  "used_bbox": {
    "x_mm": 0.0,
    "y_mm": 0.0,
    "width_mm": 2800.0,
    "height_mm": 1050.0
  }
}
```

Important fields:

- `chosen_direction`: actual row direction selected after scoring.
- `strategy`: `min_film_search` when the `min_film` search plan was chosen.
- `strategy`: `width_first_nested` for the 2D nested planner (Auto and,
  up to 256 parts, directional `width`/`height` profiles; it keeps each part's
  allowed orientation, so `rotation: "forbid"` parts are never turned),
  `width_first_rows` for the Auto bounded shelf fallback, or the shelf
  planner values `homogeneous`, `general_shelf`, `mixed`, and `none` when the
  nested candidate is not better (more placed parts, fewer sheets, or less feed).
- `min_clearance_mm`: measured minimum part-to-part clearance in the final layout.
- `used_bbox`: first-sheet occupied bounding box. In a compact vacuum layout it should start near `x_mm=0`, `y_mm=0`; the main slack should remain outside the occupied cluster.

## ErrorResponse

All errors use:

```json
{
  "status": "error",
  "error_code": "VALIDATION_ERROR",
  "message": "time_limit_ms must be >= 100",
  "details": null
}
```

| Field | Type | Description |
|---|---:|---|
| `status` | string | Always `"error"`. |
| `error_code` | string | Machine-readable error code. |
| `message` | string | Human-readable message. |
| `details` | object/null | Optional structured details. |

HTTP statuses:

| Status | error_code | Meaning |
|---:|---|---|
| `400` | `VALIDATION_ERROR` | Invalid JSON/body parse error. |
| `413` | `CONSTRAINT_ERROR` | Body too large. |
| `422` | `VALIDATION_ERROR` | Request validation error. |
| `422` | `CONSTRAINT_ERROR` | Optimization/input constraint error. |
| `408` | `TIMEOUT` | Optimization timed out. |
| `429` | `OVERLOADED` | Optimize queue wait timed out (or queueing disabled) while all slots were busy. |
| `500` | `INTERNAL` | Internal service error. |

Each admitted HTTP request shares one concurrency slot with all of its
blocking computations. If the handler is dropped, the search receives a
stop signal. A running computation can finish its current unit of work
before observing the signal. Its slot stays occupied until it exits. This
also applies to vacuum planning, initial placement and layout refinement.
The response timeout of a client is independent of when the server observes
a disconnect.

## Validation Limits

Service/env defaults:

| Setting | Default | Description |
|---|---:|---|
| `PORT` | `8088` | HTTP port. |
| `MAX_BODY_BYTES` | `5242880` | Max request body size. |
| `MAX_INSTANCES` | `5000` | Max total item instances. |
| `DEFAULT_TIME_LIMIT_MS` | `2000` | Default optimization budget. |
| `DEFAULT_RESTARTS` | `10` | Default requested restarts. |
| `MAX_CONCURRENT_OPTIMIZE` | CPU count, min `1` | Concurrent optimize requests. |
| `OPTIMIZE_QUEUE_WAIT_MS` | `60000` | How long a request waits in the queue for a free optimize slot before `429 OVERLOADED`. `0` disables queueing (immediate `429` when all slots are busy). Keep it below the caller's own HTTP timeout, otherwise the caller aborts while the request still occupies the queue. |

Request validation:

- `stock` must not be empty.
- `items` must not be empty.
- `stock.len() <= 50`.
- `stock.id` values must be unique.
- `kerf_mm >= 0`.
- `spacing_mm >= 0`.
- `trim_mm.* >= 0`.
- Trim must leave positive usable area on every stock type.
- `time_limit_ms >= 100` if provided.
- `restarts >= 1` if provided.
- Total item instances must be `<= MAX_INSTANCES`.
- Stock dimensions must be `> 0`.
- Item dimensions must be `> 0`.
- Item `qty >= 1`.

## cURL Example

```bash
curl -sS -X POST "http://localhost:8088/v1/optimize" \
  -H "Content-Type: application/json" \
  --data-binary @examples/optimize_request.json
```

Minimal inline example:

```bash
curl -sS -X POST "http://localhost:8088/v1/optimize" \
  -H "Content-Type: application/json" \
  -d '{
    "units": "mm",
    "params": {
      "kerf_mm": 2.0,
      "spacing_mm": 1.0,
      "trim_mm": { "left": 10.0, "right": 10.0, "top": 10.0, "bottom": 10.0 },
      "time_limit_ms": 1000,
      "restarts": 3,
      "objective": "min_waste",
      "layout_mode": "guillotine",
      "include_svg": false
    },
    "stock": [
      { "id": "sheet-1000", "width_mm": 1000.0, "height_mm": 1000.0, "qty": 2 }
    ],
    "items": [
      { "id": "A", "width_mm": 200.0, "height_mm": 300.0, "qty": 2, "rotation": "allow_90", "pattern_direction": "none" },
      { "id": "B", "width_mm": 400.0, "height_mm": 400.0, "qty": 1, "rotation": "allow_90", "pattern_direction": "none" }
    ]
  }'
```
