# Design: the scene in parts (phase 2, «the foundation»)

**State: proposal** (2026-12-10, on `let-go` 1947dd4). Nothing here is built. Reading and design only: no build, no run, so every size below that is not quoted from an earlier measured doc is an **estimate from the types**, and section 2 says which runs confirm it.

Phase 1 (`design-rows-made.md` §9, `design-deferred-include.md` §12) lets rows go and leaves closed pages unmade, but every change of what is made **reads the whole scene again** and swaps it whole. On ola (~1 M instructions, 130–157 k properties, ~48 chat rows, a dozen pages): 855–900 MB resident idle, 1.37 GB after the chat grew to 160 rows and shrank, a page opened in 1.5 s from the disk cache (≈0.5 s of it `prepare_readers`), and ~250 MB more resident after pages open and close.

Phase 2's goal: each page (`include … while`) and each list row is a **part**, made, attached, detached and dropped without reading or preparing the rest. Opening a page < 100 ms warm; a growing list costs per-row data; memory follows what is on screen; pictures identical.

The short version of what follows:

- **Two cheap steps come first** and are worth doing whatever is decided about parts: making the scene's memory go back where it came from (allocator and kept scenes: likely most of the 1.37 GB and the +250 MB), and shrinking what every instruction carries (estimated 130–190 MB of the ~900 MB idle). Neither touches how places work.
- **The structural design** is *tail parts*: a part's items are appended at the end of the scene's existing flat lists and drawn where it is included by a splice of the walking order, which the render already has (`plan.sequence`, the `z:` order). **No id or place of anything already there ever moves**, so the render's flat memos, `Props`, `Seen`, the readers and the zones keep their indexes. What changes is the walking order (instructions, behaviours, rules), and attach/detach.
- **Shared row templates** (a row costs only its own state, not a copy of the instructions) come last, behind a measured gate: they need a row-relative address at evaluation time, which is the one change that touches every reader of an expression.

---

## 1. How things are today: everything that holds a place

A compiled `Scene` (`src/scene.rs:3589`) is a set of flat `Vec`s. Ids are positions in them: `PropId`, `FactId`, `SignalId`, `ZoneId`, `GestureId`, `TextId`, `ImageId` are `u32` positions (`scene.rs:303–326`, made by `last_id`, `scene.rs:299`). Instructions, behaviours and rules have no id type: their places are bare `usize` indexes and `Range<usize>`s. This list is the risk of phase 2: each line is something that breaks if a place moves or a list stops being one list.

### 1.1 What the compiled scene holds by place

| Held by | Where | Refers to |
| --- | --- | --- |
| `Expr::P / H / Vel` leaves (inline in `Kid`: tag in the low 3 bits, value `<< 8`) | `scene.rs:573`, `806–819`, eval `1460–1481`, `inputs` `915`, `1140` | property, fact |
| `Content::Live(TextId)`, `Piece::Live / Pick(…TextId)`, `Style::family_from` | `scene.rs:2139–2177`, `2252` | live text |
| `Instr::Image { image: ImageId }`, `Instr::Text { measure: (PropId, PropId) }`, `FieldInstr::text`, `Instr::Window { slot }`, `ShaderInstr::shader` | `scene.rs:2377–2457`, `2523`, `2537` | image, property, text, window slot, shader |
| `Zone::at` — *the instruction a zone stands at* (`zone_under` sets `at: self.instrs.len()`) | `scene.rs:2737`, `3999–4001` | instruction |
| `Zone::zblock`, `Zone::within: Option<ZoneId>`, `Zone::scrolls: Option<PropId>` | `scene.rs:2738`, `2750–2754` | z-block, zone, property |
| `ZBlock { range: Range<usize>, parent }` | `scene.rs:2823` | instructions |
| `Hint { instrs: Range<usize>, signal }` | `scene.rs:2836–2848` | instructions, signal |
| `Span { instrs, behaviors, rules }` (a copy per monitor) | `scene.rs:3747` | three ranges |
| `Page { instrs, behaviors, rules, def, leavable, out }` | `scene.rs:3757`; set by the compiler's two marks, `language/compiler.rs:1928–1975` | three ranges (props and zones of a page are **not** recorded as ranges: they are pushed in passes 0, 1 and 2, so a page's props sit in up to three stretches) |
| `copy_rules: Vec<(usize, Range<usize>)>`, `twin_of: Vec<usize>` | `scene.rs:3684`, `3695` | rules |
| `zone_springs: Vec<(ZoneId, PropId, PropId)>` | `scene.rs:3617` | zone, properties |
| `Behavior::*` (`prop`, `Sort { ord, pos }`, `Places { at }`, `Keep { scroll, pinned }`, `Stick`, `Gaze`) | `scene.rs:2577–2610` | properties, facts |
| `Rule { when: Trigger, guard, effects }`: `Trigger::Press(ZoneId)` … `Away { also: Vec<ZoneId> }`, `Submit(TextId)`, `On(SignalId)`; `Effect::Fact(FactId)`, `FactAt(Vec<FactId>)`, `Impulse(PropId)`, `Fling { prop, pinned }`, `Ripple(ZoneId)`, `Gesture(GestureId)`, `FocusField(TextId)`, `Text(TextId)` | `scene.rs:3292–3435`, `3510` | zones, texts, signals, facts, props, gestures |
| `Layer.presences`, `pose`, `postures`, `Popup::open`, `locale`, `text_versions`, `shader_clock`, `clock` | `scene.rs:3629–3705` | props, facts, texts |
| `RowsMade::count: FactId`, `Rows::lists` | `scene.rs:3719–3743` | fact, index in `cut` |
| `Zone::under: Arc<Vec<Transform>>`, `ZArrangement { order, zone_rank }` | `scene.rs:2734`, `2917`; `z_arrange` `3005–3065` | shared transforms; instruction order; zone ranks built **from `z.at`** |
| `Scene::source(zone)` (`line / 1_000_000` = file number) | `scene.rs:3070` | `sources` |

### 1.2 What builds those places

- **Pass 2 of the compiler** pushes into `e.instrs` (64 sites in `compiler.rs`), `e.props` (21), `e.zones` (1, `zone_under`), rules (8), `e.behaviors` (12), `e.pages` (3), `e.spans` (1, `compiler.rs:1117`), `e.zblocks` (1). Names made by the **copies counter** (`·placed12`, `#Chip77`) are numbered by how many came before (`design-rows-made.md` §2, cure 1): a page or a row read before them shifts every later such name.
- **Stamping** (`language/stamp.rs`): a row learned is carried to row *k* by `Reloc` (`stamp.rs:1041`). Its own items are shifted affinely (`prop_slow`, `stamp.rs:1150`: `x - src.props + dst.props`; the same for facts, texts, images, instructions `1258`, z-blocks `1266`); everything from before the row is found **by its name carried** (`said.5.text → said.6.text`, `stamp.rs:1153–1168`). This is already a relocation function from one row's items to another's — the piece phase 2 reuses at run time.
- **Rows made / pages left out** (`language/rows.rs`: `FIRST` 48, `CUT_ABOVE` 64, `INNER_FIRST` 4 at `rows.rs:35–40`; page keys `page:N` `rows.rs:232–272`) change *what the compiler reads*, so every list after a cut `for` or a left-out page has other places in each reading.

### 1.3 The disk cache and the reading road

- `scene_cache.rs`: one file per **whole scene** per combination of rows and pages asked (`key(path, rows)`, `scene_cache.rs:119`, the `rows` string carries `page:N`); up to 6 versions a key, 1 GB in all. `load` reads the whole body and deserialises it (`try_version`, `185–236`); `store` serialises it whole (`299`).
- `scene_disk.rs`: compact serde format; shared `Kid` nodes and `Arc`s written once and numbered (`scene_disk.rs:75–92`, `95–`). Node numbering is per file: nothing shared between two files.
- `scenes/from_file.rs`: `read_noted` (cache or compile, `106`), `prepare` (`127`, calls `render::prepare_readers` or puts back what a kept scene carries), `KEPT` scenes given back on a save that comes back (`143–251`; up to 2, ≤ 1 000 000 instructions together, 600 s), `let_go_and_grow` (`286–442`: grow, let go, page in, page out — all by `read_again`), `read_ahead` (`497`, compiles a scene with one page in at idle priority and stores it), `read_again` (`546`: a **new thread each time**, named `rows`, reads, `shrink`, `prepare`, sends `ToRender::Scene`).

### 1.4 `prepare_readers` (≈0.5 s of a page opening)

`render.rs:9213`. Two things, on two threads, for the **whole** scene, at every reading:
- `Readers::build` (`render.rs:9257`): for every behaviour, what it reads, deep through earlier `bind`s; then `facts: Vec<Vec<u32>>` and `props: Vec<Vec<u32>>` (a `Vec` header per fact and per property). Keyed by `behaviors.as_ptr() ^ len` (`9221`, `9337`): **a scene with other behaviours is another scene**.
- `Onlookers::work_out_now` (`render.rs:9731`): which properties are named *outside* the drawing, found by **printing with `{:?}`** every zone, z-block, hint, layer, gesture, rule, surface, popup, model, page… and scanning the text for `PropId(` (`NamesProps`, `9680–9714`), on up to 8 threads; then a CSR of behaviour edges (`9838–9907`). Keyed by behaviours' pointer and property count (`9717`).
- Both are cloned into `Origin::prepared` (kept with the scene) and into two statics (`9222–9229`).

### 1.5 The render thread: what it keeps by place

**At a scene's swap** (`ToRender::Scene`, `render.rs:1159–1440`): properties carried **by name** through a `HashMap` of the old scene's (`1181–1207`; the compiler's own `·` names re-settled by `settle_made_now`, `11303`, for 8 frames); facts by name (`1213–1215`); texts by name (`1307–1308`); held zones (drag, handle, carry, last click, wheel latch, hover after a growth) by zone **name** (`1220–1240`); the field being edited by text name (`1241–1249`); a text selection kept only if **the instruction at the same index prints the same** (`1251–1259`); `was_live`, `inside` per zone; `follows`, `blinks`, `layers`, `rules: Vec<RuleState>` rebuilt per behaviour/layer/rule (`1261–1288`); `keeps`/`sticks` by behaviour index, carried by their scroll's name (`1186–1199`, `1408–1431`); pictures compared by `{:?}` (`1316–1328`); the old scene dropped or kept **on a new thread** named `old scene` (`1369`); `draw.new_scene()`, `compose_memo = None`, `zone_memo` reset, hints unpublished, `agent_index = None` (`1379–1407`).

**Every round, indexed by instruction place:**

| State | Where | Per instruction |
| --- | --- | --- |
| `DrawList::shape_memo`, `md_memo` (`Vec<Option<Box<…>>>`, resized to `instrs.len()`, keyed by `(instrs.as_ptr(), len)`) | `gpu.rs:235`, `240`, `2654`, `2675–2681` | 16 B + a box for each body/markdown drawn |
| `Plan { asleep, sequence, closes, emitters_before }` | `gpu.rs:825`, `2760–2795` | 1 + 8 + 8 + 4 B |
| `stretch_list`, `stretch_at`, `kept: Vec<Option<Kept>>`, `text_stretches` (by text), `by_prop` (by property) | `gpu.rs:179–212`, `2797–2904`; `Kept` `gpu.rs:765` | 4 B + per stretch |
| `DrawList::hidden` (and `last.hidden`) | `gpu.rs:2926–2937` | 2 B |
| `draw.skip` (asleep ranges), `draw.order` (the `z:` permutation) | `render.rs:5667`, `5675` | 8 B (order) |
| `ZArrangement.order`, `.zone_rank` | `scene.rs:3033–3064` | 8 B + 24 B a zone |
| `absent` ranges (closed copies' spans + asleep pages) for zones, behaviours, rules | `render.rs:2541`, `2843`, `3357–3364`, `4256` | — |
| `ZoneMemo { hidden: Vec<bool>, read_at, read_mask … }` — `hidden` **cloned and compared whole** each round (`holds`, `10075–10084`) | `render.rs:10024` | 1 B (+ per prop 9 B) |
| `ComposeMemo { props, facts, seen, texts, skip, order, selected … }` | `render.rs:10191`, `6086` | per prop 8 B |
| `clip_rects` (`vec![None; instrs.len()]`) | `gpu.rs:7750` | 20 B, when asked |
| `Texts::last: HashMap<usize, Arc<Layout>>`, `last_live` — the text workshop's layouts **by instruction place** (`forget_places`, `text.rs:1780`) | `text.rs:1490–1509` | per text drawn |
| `TextSelection.at`, `draw.selectable[].at` | `render.rs:8188`, `3029` | — |

**Indexed by behaviour / rule / zone / property:** `Readers` (`9175`: `Seen3` ×3, `dirty`, `bits`), `Follows` (`9096`), `AwakeBehaviors` (`8620`), `RuleIndex` (`8832`: `always`, `with_events`, `inputs`, `looked` — `wake(asleep_rules)` `8875`), `RuleState` per rule, `ZoneSprings` (`10052`), `NameIndex` (`8791`), `Props` (`9428`: `all`, `listed`, **eight `lists` initialised to every property**, `moving`, `in_moving`), `Onlookers` (`9657`), `rows_count`/`rows_over` (`11280`).

### 1.6 The logic (Luau) side

The logic names **only the boundary, by name**: `Event::NewScene(facts, texts, …)` carries names and values (`scene.rs:4556`, built in `from_file.rs:803`, taken in `logic_luau.rs:2451`), and `ToRender::Fact/Text/Signal` are by name (`scene.rs:4117–4126`). It holds no zone, property or instruction place. The two exceptions are internal: `ToRender::LiveValues(Vec<(FactId, f32)>)` (facts, which stay in the base) and `Command::Animate/Impulse(PropId)` (Rust scenes only). **Parts never touch the boundary (facts, texts, models, events stay in the base — `design-deferred-include.md` §3), so the logic needs no change and no `NewScene` on attach/detach.**

### 1.7 Agents (`--say`, `describe`, `press`), screen readers, hints

- `agent::describe` (`agent.rs:266`) walks every zone; `sight.gone(z.at)` tests a zone's instruction against absent ranges (`277`, `622`, `636`, `662`, `681`); a zone that is a field or a window is found by `scene.instrs.get(z.at)` (`175`, `218`, `243`); **document order is `z.at`** (`417`).
- AccessKit: a zone's node id is its zone index + 2 (`a11y.rs:40`); a text node's id is built from its instruction order (`a11y.rs:236–249`).
- `hint.rs`: a zone belongs to a hints element when `hint.instrs.contains(&zone.at)` (`hint.rs:97`, `104`); the walked zones are remembered by index and checked by name (`211–215`).

---

## 2. Where the memory goes, as far as the types tell

### 2.1 Sizes (from the types and earlier docs; **to be confirmed by M1**)

| Thing | Size | Notes |
| --- | --- | --- |
| `Instr` | 72 B (`scene.rs:2459–2461`; `size_of` printed by `scene-memory`) | one per instruction, in one `Vec` |
| `Expr` | ~32 B (largest variant `Pick(Kid, Vec<Expr>)`) | **inline** wherever a field is `Expr`, not `Kid`: `Shape`'s points and radii, `Solid.alpha`, `Zone.active`, `Image.target`, `Color = [Expr; 3]` |
| `Kid` | 8 B; a node 40 B asked / 48 B taken | leaves inline; nodes hash-consed while a scene is read |
| `Shape::Rect` / `Arc` / `Ellipse` | 5 × `Expr` ≈ 160–170 B (+ box) | `Box<Shape>` per `Solid`, `Shape`, and inline in every `Zone` |
| `Color` (boxed in `Solid`, `Paint`) | 96 B | per instruction, even when it is a theme fact |
| `Style` (boxed per `Text`) | ~250–300 B (≤ 384 asserted, `scene.rs:4906`) | per text instruction, **never shared** |
| `Box<Point>` (Text `at`) | 64 B | |
| `Zone` | ~450 B (inline `Shape`, `active`, three `Option<Content>`, `yields`…) | |
| `Animated` (a property at run time) | 24 B (`x, v, target, Spring`) | plus the compiled `(&str, f32, Spring)` ~32 B |
| Render, per property | ~150–200 B: `Props` (8 lists × 4 B, `listed`, `moving`), `Readers` (`Vec` header + `Seen3` ×3 × 8 B), `by_prop` (`Vec` header), `ComposeMemo` 8 B, `ZoneMemo` 9 B | 157 k props ≈ 25–30 MB |
| Render, per instruction | ~60–80 B: memos' pointers 16, `sequence` 8, `closes` 8, `order` 8, `emitters_before` 4, `stretch_at` 4, `asleep`/`hidden`×2/`ZoneMemo.hidden` 4 | 1 M instructions ≈ 60–80 MB |

From `design-stamped-rows.md` §6: kinds on ola were `Solid` 37 %, `Transform`/`Opacity` and closings 35 %, `Text` 11 %. Putting those together, an instruction costs about **72 B + ~150–250 B of boxed payload + ~100–150 B of its own expression nodes + ~70 B in the render ≈ 400–550 B**. With ~1 M instructions that is **~400–550 MB of the ~900 MB idle**; the rest is the GPU driver, fonts and the glyph atlas, text layouts, Luau's data and the program. **M1 and M4 confirm or correct this split before anything structural is started.**

### 2.2 A stamped row: what is duplicated and what is shared

A chat row is ~6 600 instructions, ~180 zones, ~200 rules (`design-stamped-rows.md` §6, `design-rows-made.md` §1).

| Per stamped row | Duplicated? |
| --- | --- |
| The 6 600 `Instr` (72 B each) | **yes**, a copy each |
| Their boxed payloads (`Shape`, `Color`, `Paint`, `Style`, `Content`, `Point`) | **yes**: a `Box` is cloned, even when identical (a style, a theme colour) |
| Expression nodes that read nothing of the row | **shared** (hash-consed, `Kid`) |
| Expression nodes that read a row property or the record's facts | **yes** (the leaf's id differs, so every node above it differs) |
| Zones (shape inline), rules, behaviours | **yes** |
| Its properties, its render memos (shape memo, kept stretches, zone memo) | per row by nature (this *is* per-row state) |
| `Arc<Vec<Transform>>` under zones | shared between the zones of the row, not across rows |

Estimate: **~1.5–2.5 MB a row** (6 600 × 300–400 B, plus zones and rules), so **~70–120 MB for 48 rows, ~250–400 MB for 160**. What a row really needs of its own: its properties (hover springs, layout sums), the ids of its record, and render memos for what is drawn: tens of KB.

### 2.3 Memory that does not come back (the 1.37 GB, the +250 MB)

Each reading builds a whole second scene while the first is on screen, so the peak is two scenes plus the compiler's or the deserialiser's leftovers. Three things the code suggests keep it afterwards, to check with M4:
1. **Threads that die.** Every reading runs on a new thread (`read_again`, `from_file.rs:547`; `read_ahead` is long-lived), and the old scene is freed on another new thread (`render.rs:1369`). mimalloc gives each thread its own heap; when the thread ends, its segments are abandoned with their free pages, and a block freed later from another thread goes back to that abandoned segment. `alloc_report::collect` (`mi_collect(true)`, `alloc_report.rs:193`) collects only the **calling** thread's heap. Freed but committed pages in abandoned segments would show as RSS the heap counts as free: exactly "live heap back to idle, RSS not".
2. **`KEPT` scenes.** Up to 2 scenes kept together under 1 000 000 instructions (`from_file.rs:158–161`): ola's scene is now about that size, so one whole scene (~500 MB) can be kept for 600 s after a save. A page opening or a growth does not keep one (its `rows` differ: `from_file.rs:209`), but a save does.
3. **`release_memory`** (`platform/mod.rs:1569`) only `malloc_trim`s glibc, which is not the heap in use.

### 2.4 Runs I would like you to do (M1–M7)

All on ola's scene as installed, the machine as quiet as you can. Commands are indicative; the paths are yours.

- **M1 — heap by size and the type sizes.** `cargo run --release --example scene-memory -- <ola scene>`; then the same with `PLEAMAR_ROWS=160` and `PLEAMAR_ROWS=96`. The per-row cost is the difference / rows; the histogram says how much is 48-B node boxes, ~96-B colours, ~176-B shapes, ~300-B styles, and the `size_of` lines give `Instr`, `Expr`, `Shape`, `Style`, `Zone`, `Color` exactly.
- **M2 — instructions by kind.** `FINGERPRINT_KINDS=1 cargo run --release --example scene-fingerprint -- --no-hash <ola scene>`.
- **M3 — what is made.** `PLEAMAR_STAMP_LOG=1 pleamar --check <ola scene>`: the lists cut, pages left out or always made, and per `for` whether its rows were stamped. I would also like the instruction count per page and per list; no tool prints it today (step 0 adds a 20-line example for it).
- **M4 — live heap against resident memory.** A build with `--features alloc-report`, run with `PLEAMAR_MEMORY=1`, and `/proc/<pid>/smaps_rollup` sampled: (a) idle 60 s after start; (b) chat grown to 160, then a chat of 20, 60 s after the rows are let go; (c) a page opened and closed three times, 60 s after the last `keep`. Then the same three with `MIMALLOC_PURGE_DELAY=0`, and once with the system allocator (`--no-default-features --features luau,accessibility`). If the heap's live bytes come back and RSS does not, it is retention (§2.3), and step 0 is the cure.
- **M5 — a page opening, by part.** `PLEAMAR_TIMING=1 PLEAMAR_SCENE_CACHE_LOG=1`, a page opened warm: the lines `cache · … read from … in N ms (… the scene N ms)`, `timing · who would see what moves …: worked out in N ms`, and `pages · … on screen N ms after its condition held`.
- **M6 — the logic's share.** The `PLEAMAR_MEMORY=1` lines for the Luau VM (`logic_luau.rs:2233`) in (a) and (b).
- **M7 — the render's share.** The `PLEAMAR_MEMORY=1` render parts list (`render.rs:10783`, `gpu.rs:1462`) in (a) and (b): shape memo, stretches kept, zones, props.

---

## 3. The design: tail parts

### 3.1 The unit

A **part** is one of:
- a **page**: what an `include … while` reads, without its boundary (facts, live texts, models, events, signals, images, fonts, services stay in the base, as phase 1 already does);
- a **row body**: what one row of a cut `for` draws (§3.5 splits a row into a small *slot*, which stays in the base, and its *body*, which is the part);
- in step 5, a **template**: a row body shared by all the rows of a list, with each row's own state apart.

The **base** is everything else: the scene as it is read with every page left out and every list at zero row bodies. A part holds its own lists, in the same shapes as the scene's: `instrs`, `props`, `zones`, `rules`, `behaviors`, `zblocks`, `hints`, `zone_springs`, `prop_aliases`, plus the ids it reads outside itself (§3.2). It never holds facts or texts.

### 3.2 Addressing: parts at the tail, nothing moves

Two ways to give a part's items ids were weighed (section 4 says why the other one lost). The chosen one:

- **Compiled**, a part's ids are **part-local**: its first property is 0, its first zone 0, its first instruction 0. What it reads outside itself is either a **base id** (absolute: the base never moves) or, for a row inside a page, an id of the **enclosing part** (part-local to it, resolved when the outer one is attached). Section 4 of `design-deferred-include.md` (nothing outside names the page's things) is what guarantees that the base never names a part: the compiler already enforces it for pages, and §3.5 makes it true for rows.
- **Attached**, a part's items are **appended at the end** of the scene's lists — or put in a hole of the same size left by a part detached before (§3.4) — and its local ids are rewritten once to those places (**relocation at attach**, the same carrying `stamp.rs`'s `Reloc` does, applied to a compiled part instead of inside the compiler). From then on its ids are ordinary dense `u32`s.

So at run time there is still **one flat list** of each kind, with dense ids: `Props`, `Seen`'s bitsets, `Readers`, the memos indexed by property or zone, the zone list, `RuleState`, `ZoneMemo` — none of them changes what an index means. Attaching **extends** them; nothing before moves; a text selection, a held zone, a hover, an editing field and a node id keep their index across any attach or detach elsewhere. That is what makes this design cheaper and safer than "an instruction's place becomes a pair (part, index)" (`design-deferred-include.md` §7 step 2).

### 3.3 Where a part is drawn: orders, spliced

A part at the tail must be **walked where it is included**, not at the end. The base keeps, at the include (or at the row's place in its stack), one instruction `Instr::Part(slot)` that draws nothing. Three orders say how things are walked:

- **instructions**: `plan.sequence` (`gpu.rs:2769–2772`) is already an arbitrary permutation of places (it is how `z:` reorders): it becomes the base order with each attached part's range spliced in at its `Part` mark, then the `z:` arrangement applied **within** each part (a part's `z:` groups are siblings among themselves; a `z:` sibling across a part's edge makes the part "always made", as phase 1 does for a boundary below its level);
- **behaviours**: walked in the same spliced order (a row's `bind`s before its stack's `Places`, as today, so nothing is a frame late), and `Readers::build`'s "only binds declared before it" (`render.rs:9293–9301`) compares **ranks in that order**, not indexes;
- **rules**: fired in the spliced order, so two rules hearing the same signal or key fire in the order they are written, as today.

Each order is a `Vec<u32>` (4 B an item) rebuilt on attach/detach in O(n) (1 M instructions ≈ 1–3 ms), together with a **rank** array (place → position in the order). Everything that asks "is this instruction inside that range" today (`Zone::at` against `hint.instrs`, against a page's or a copy's span, `zone_rank`, `describe`'s document order, a11y's text order) asks it of **ranks** instead: one array lookup, and a part spliced inside a range is inside it.

A `Span` (a copy per monitor) or a `Page` asleep stops being a single range: it is its own range plus the ranges of the parts attached inside it (the rank interval of its marks covers them, so the change is to test by rank).

### 3.4 Lifecycle

| | What | Where | Cost |
| --- | --- | --- | --- |
| **make** | a part image: compiled (cold: the whole scene with that page in, on the scenes thread, as phase 1's reading) or read from its own file in the disk cache (warm) | scenes thread | cold: a scene's compile (1.3–6 s on ola, as today); warm: the part's bytes only |
| **attach** | reserve places (a hole of its size, or the tail), relocate its ids, prepare its readers and onlookers **for its own behaviours and rules only**, send `ToRender::Attach` | scenes thread, then render | relocation O(part); on the render: extend lists, splice orders, seed `RuleState`/`ZoneMemo`/`Props` entries at their written values, forget the text workshop's layouts at those places (`Texts::forget_places` for the range) |
| **detach** | unsplice, give the places back as a hole (props reset and still, zones made inactive, rules and behaviours emptied, instructions dropped to a payload-less placeholder), drop the render's memos and kept stretches for the range | render, then the scenes thread frees the image | O(part) |
| **drop** | the image freed (its disk file stays) | scenes thread | — |

Holes: a hole is reused by the next part of the same size (a page opened again lands where it was; a row let go leaves a hole a new row of the same list fills). A hole at the tail is truncated. If holes pass a quarter of a list, it is compacted when the person is quiet: the parts after the hole are moved down and relocated again (the same operation as attach), which the render takes as a detach and an attach of those parts. Facts and texts never have holes (they are the base's).

`keep` and the timings of phase 1 stay as they are (`from_file.rs:360–398`); what changes is that `page in` / `page out` / `more rows` / `fewer rows` send an attach or a detach instead of `read_again`. **Reading the whole scene again stays** for a save, a changed file, a scene that does not read in parts (§3.8), and as the fallback (`PLEAMAR_PARTS=off`).

### 3.5 Rows

A row of a stack does more than draw: its length feeds its stack's `Places`, `·placed`/`·along` sums, `keep: visible`'s `starts`/`lengths`, a `wrap` grid's lines (`design-rows-made.md` §2 and §8). Those are the stack's (the base's) and read the row: with the row a part, the base would name a part. So the compiler splits each copy:

- **the slot** (base, one per copy up to `max`): the few properties and facts the stack reads of the row — its place, its length, its presence. Ola's 160 × ~5 properties: ~20 KB. The stack's sums are compiled for all `max` slots, as they are for `PLEAMAR_ROWS=all` today, with a slot past the bodies attached reading as not there (its presence fact, as a record past `count` does now).
- **the body** (a part): everything else the row draws and does. It writes its slot's length (a `bind` into a base property is allowed: writing the base is what a page may do too, `design-deferred-include.md` §4).

Growing a list is then: carry the learned row body to row *k* (stamp's `Reloc` on a compiled part: by-name lookups against the base's name tables, which the scene has) and attach it. **No reading of the scene.** Measured cost of carrying today: ~9 ms for a 6 600-instruction row (`design-stamped-rows.md` §6), plus its attach. So growth can be fine-grained: instead of 48 → 96 → 160, rows can be made **for what the window shows plus a margin** (e.g. 16 ahead, 16 behind), and let go behind. That, not templates, is where "memory proportional to what is on screen" comes from first.

Rows that stamping refuses today (`design-stamped-rows.md` §3: `index` read while drawing, a page in a row, a write to something made before it…) are made by compiling the scene with more rows, as phase 1 does, and taken apart into bodies after: same parts, slower to make.

### 3.6 Shared templates (step 5, gated)

A template is one compiled row body shared (`Arc`) by every row of its list. Each row keeps: the base places it was given (dense offsets for its properties, zones, rules, behaviours), a **slot table** (the ids it reads outside itself: its record's facts and texts, its slot, an enclosing part's things — tens of `u32`), its `Animated`s, its `RuleState`s, and render memos for what of it is drawn.

What it needs is evaluation **relative to a row**: a template's leaf `P(local)` means "property `local` of the row being drawn". `Kid`'s leaves keep their kind in the low 3 bits and their value from bit 8 (`scene.rs:796–816`): bits 3–7 are free, so a **"row-relative" flag** on `P`, `H`, `Vel` (and on `Content::Live`'s `TextId` through a slot) costs no new kind. `Ctx` (`scene.rs:330`) gains `row: Option<&RowCtx>`; `eval` of a flagged leaf adds the row's offset or looks up its slot. Unflagged leaves (every base expression, every page) go the way they go now.

That one change reaches **every reader of an expression's ids outside `eval`**: `Expr::inputs` (readers, onlookers, `RuleIndex`), `Seen` (it must note the resolved id), `texts_named` (`text_stretches`), the text workshop, `agent::describe` (labels), a11y, `clip_rects`, `Onlookers`' `{:?}` scan (which must run on the template once and be relocated per row), the stretches kept, `ZoneMemo`. And a template's instructions are no longer at a place of their own in the flat list, so their memos are per row: the render's walk enters a template with its row's `RowCtx`, and per-instruction state for a template is held per row (`Vec` per attached row, indexed by the template's local place). That is the "(part, index)" change, but confined to templates.

What it saves: per row, the instructions, their payloads and the expression nodes that read the row — estimated 1.5–2.5 MB a row today, to tens of KB. With rows made for the window (§3.5), that is ~30–80 MB on ola's chat; with 160 rows made, 250–400 MB. **The gate**: after steps 0–4, if M1/M4 show rows' instructions under ~10 % of resident memory with rows made for the window, step 5 waits.

### 3.7 The disk cache

- **The base** is cached as today, but its key no longer carries rows or pages (they are not in it): one base file per scene version.
- **Each page part** has its own file, keyed by the base's key + the page's `def` + the inputs its reading noted (`language::inputs`, as now), and **with its prepared readers and onlookers** (relative to the part, relocated at attach): opening a page warm reads a file proportional to the page.
- **Each list's learned row body** (or template) has its own file, so growing a list after a restart needs no compile.
- `scene_disk` stays the format (a part is a serde struct like a scene). Nodes are not shared across files: a part's nodes that are the same as the base's are duplicated after reading (small; noted in M1 as nodes before and after).
- Base-invariance check (step 2's gate): the base's bytes are the same whatever pages and rows are asked.

### 3.8 What the language user sees

Nothing new. `include … while … keep`, `for … key … max` read and behave as in phase 1: a page appears when its part is attached (now ~one frame warm), its properties start at their written values each time it is made (as phase 1), rows appear as the list reaches them. `--check` says, per page and list, whether it is made in parts or always made and why (as `pages · always made …` does now). `PLEAMAR_PARTS=off` reads again as phase 1 does; `PLEAMAR_ROWS=all` and `PLEAMAR_LET_GO=off` keep their meaning.

---

## 4. Alternatives, including the cheap ones

**Put first, because they are cheap and likely large:**

- **Give memory back (step 0).** If M4 shows RSS staying up while the heap's live bytes come back, the 1.37 GB and the +250 MB are retention, not structure: one long-lived scenes thread that reads, compiles, deserialises and frees every scene (no thread that dies holding a heap), `mi_collect` on it and on the render after a swap, and a `KEPT` budget in bytes (or none above a size). One or two days, no change to a scene. This likely gets more of the owner's "far too high" numbers than any structural step, and is the first thing to try.
- **Shrink what each instruction carries (step 1).** (a) Share identical payloads: `Box<Style>`, `Box<Color>`, `Box<Paint>`, `Light`, `Glass`, `Shadow`, literal `Content` become `Arc`s, made the same one while a scene is read (as `Kid` nodes are: their children are already shared, so a key is a few words), written once by `scene_disk::shared`. A style or a theme colour is the same in every row and most texts: estimated 50–80 MB. (b) `Expr` → `Kid` inside `Shape` and `Point` (and `Zone.active`, `Image.target`, `Solid.alpha`), as `Transform` already did without changing the fingerprint (`scene.rs:2459–2462`): a `Rect` from ~170 to ~48 B; estimated 60–70 MB. (c) The render's per-instruction vectors in `u32`, the memos as sparse maps over what is drawn, `ZoneMemo.hidden` by generation instead of clone-and-compare: 20–40 MB and less work per round. **Altogether 130–190 MB of the ~900, every scene, no structural risk.** This is about as much as shared templates would save at 48 rows, at a fraction of the risk; templates only pull ahead when a list is long.
- **Cache `prepare_readers` with the scene** (in step 0): it is a pure function of the scene and ~0.5 s of a 1.5 s page opening. Stored beside the scene in its cache file, a warm opening loses that half second before any part exists.

**Rejected:**

- **Places set aside** (`design-deferred-include.md` §7 step 1): compile the whole scene once to give every page its places in the middle of each list, holes while closed. It needs the counts of every page before anything is shown, keeps holes for every page always, and with rows it would reserve `max` rows' worth of places (160 × 6 600 instructions). Tail parts give the same stable ids with holes only for what was made and let go.
- **Two-level ids everywhere** (an id is `(part, local)`, `props[part][local]`): `Ctx.props` stops being a slice, `Seen`'s bitsets become sparse, every `props[k]` and every `Vec` indexed by property or zone changes, and each leaf costs one more load. Tail parts keep dense ids and pay only at attach.
- **An instruction's place as `(part, index)` for every part** (§7 step 2 of the page design): every memo, range and `Zone::at` at once. Tail parts keep flat places; only templates (step 5) need per-row memos, and only for the template's own instructions.
- **Compiling a page alone** (snapshot of the compiler's state at the include, `design-deferred-include.md` §10 (b)): a second way into the compiler that every statement would have to respect. The cold path compiles the whole scene with the page on the scenes thread (as now), takes its part, and keeps it on disk; reading ahead (already built) makes the warm path the usual one.
- **One mimalloc heap per scene, destroyed whole**: what outlives a scene (interned names, `Arc`s handed to the render, the text workshop) would be destroyed with it. A long-lived thread gets most of it safely.
- **Each expression tree in one block** (`exp2-flat`): measured −4 % for +5 % reading time; parked, and still parked.
- **`Instr` below 72 B** (an index into side tables per kind): ~50 MB on 1 M instructions, every `match` on `Instr` touched. The payloads (step 1) are bigger and cheaper; revisit after M1.

---

## 5. Staged plan

Each step ships alone, keeps `PLEAMAR_PARTS=off` (or the step's own switch) for comparison, and is verified with **scene fingerprints against the previous binary** (`examples/scene-fingerprint.rs` over the 445 scenes of `tests/` and `examples/`, the 50 of the docs, and ola's) plus **one film** for what it touches. Per the project's rules: scoped tests only, no full suite twice, one release measurement at the end of a step.

| # | What changes | Risk | Verified by | Expected gain | Size |
| --- | --- | --- | --- | --- | --- |
| **0** | (a) A long-lived **scenes thread**: `read_again`, `read_ahead`'s store, cache reads and the old scene's drop go through it; `mi_collect(true)` on it after a drop and on the render after a swap. (b) `KEPT` budgeted in bytes (`PLEAMAR_SCENES_KEPT_MB`; by default no scene above ~300 MB is kept). (c) `Prepared` (readers, onlookers) **stored in the cache file** and given back with the scene. (d) A 20-line `examples/scene-parts.rs` printing instructions/props/zones/rules per page and per cut list (for M3). | low: no scene changes; (c) changes the cache format (`FORMAT` 3) | fingerprints unchanged (nothing compiled changes); film `tests/page_let_go.rs` and `tests/rows_let_go.rs` frames identical; M4 (b) and (c) before/after | the +250 MB and most of the 1.37 GB (if M4 confirms retention); page opening 1.5 → ~1.0 s | **1–2 days** |
| **1a** | Shared payloads (`Arc` + made-the-same while reading) for `Style`, `Color`, `Paint`, `Light`, `Glass`, `Shadow`, literal `Content` | low–medium: every place that builds or mutates them (`settle_effects`, `stamp.rs` carrying) goes through `Arc::make_mut` | fingerprints identical (an `Arc` prints as what it holds); `PLEAMAR_SCENE_CACHE_VERIFY`; `tests/stamp-*.plm` fingerprinted with stamping on and off | 50–80 MB (M1 says) | 2–3 days |
| **1b** | `Expr` → `Kid` in `Shape`, `Point`, `Zone.active`, `Image.target`, `Solid.alpha` | low: mechanical, as `Transform` was | fingerprints identical; `size_of` test tightened; one film with shapes and zones (`examples/figures.plm`) | 60–70 MB; reading a little faster | 2–3 days |
| **1c** | Render per-instruction state: `u32` orders and ranks, sparse shape/markdown memos, `ZoneMemo.hidden` by generation | low–medium | films: `growtest`, 7 000-rows-moving timing not slower | 20–40 MB; less work a round | 2 days |
| **2** | **Compiler part addressing, flat output**: pages' (and, behind a switch, row bodies') items go to part-local lists with their own copies counter; at the end they are put back where they were (`flatten_in_place`) — the scene is today's, byte for byte. The base is also produced alone and compared: **its bytes are the same whatever pages and rows are asked**. The row slot/body split is made here. | medium: compiler only; nothing at run time changes | fingerprints identical for all scenes (in place); base-invariance test over every scene with pages or cut lists, ola's included | none by itself: it is the gate for 3 and 4 | ~1 week |
| **3** | **Pages as tail parts at run time**: `Instr::Part`, spliced orders and ranks (§3.3), attach/detach/holes, ranks for spans, hints, `describe`, a11y; page parts in the disk cache with their prepared readers; `page in`/`page out` attach and detach instead of reading again | **high**: the render's walk, every range test, rule and behaviour order | fingerprints of the base and of `flatten_in_place` identical; film `tests/page_let_go.rs` against `PLEAMAR_PARTS=off`: **every** frame the same, the frames after each opening included (they differ today); a new film opening, closing, reopening two pages in both orders with a hint, a selection and a held zone; `describe` and the a11y tree compared before and after | page open < 100 ms warm; closed pages hold nothing but their holes; no whole-scene swap for pages | ~2 weeks |
| **4** | **Rows as tail parts**: growth by carrying the learned row body at run time and attaching it; let go by detaching; rows made for the window ± a margin; the learned body in the disk cache | **high**: stacks' sums and `stick: end`/`keep: visible` across attach; keyed lists' copies | fingerprints (base, flattened); films `growtest`, `tests/rows_grow_live.rs`, `tests/rows_let_go.rs`, `tests/inner_rows_grow.rs` frame-identical against `PLEAMAR_ROWS=all` after growth (today they differ by a frame at the reading) | a list grows in ~10 ms a row with no reading; chat memory follows the window (est. −50–100 MB at rest on ola) | ~2 weeks |
| **5** | **Shared templates** (§3.6): row-relative leaves, `RowCtx` in `Ctx`, per-row slot tables and memos | **highest**: every reader of an expression's ids; evaluation speed | fingerprints of `flatten_in_place` (templates instantiated) identical; films of step 4 identical; benchmark "7 000 rows moving" and Vitreus's pointer film: not slower | per row 1.5–2.5 MB → tens of KB; worth 30–80 MB with rows made for the window, 250–400 MB at 160 | 2–3 weeks; **only if the gate in §3.6 passes** |

The order 0 → 1 → 2 → 3 → 4 → 5 is also the order of value per risk. 0 and 1 are independent of the rest and of each other; 3 needs 2; 4 needs 2 and most of 3 (the splice); 5 needs 4.

### The main risks, and how each is caught

1. **An order that changed.** A part walked at the tail instead of at its mark draws over what it should be under, fires its rules after others, or runs its `bind`s a frame late. Caught by frame-identical films against `PLEAMAR_PARTS=off`, which phase 1 could not ask (its openings differ for a few frames); `PLEAMAR_CHECK_DIRTY` for the behaviours.
2. **A range test that was not moved to ranks** (`hint.instrs`, a copy's span, `absent`, `gone`): a zone of a page in a hints group not offered, a copy's page not put to sleep with it. Caught by the step-3 film with a hint and a copy per monitor, and by grepping every `Range<usize>` over instructions (section 1 lists them).
3. **A place reused too soon**: the text workshop's layouts, a kept stretch, an AccessKit node, a selection at a place that a new part now holds. Caught by the film that closes one page and opens another into its hole, and the a11y tree compared.
4. **The base is not the same with a part in and out** (a copies counter, a boundary declared below its level, a `let` read from a page): caught by step 2's invariance test before anything runs on it; such a page or list is "always made", as phase 1 does.
5. **Evaluation slower** (step 5 only): caught by the benchmarks; the flag costs one branch on base leaves.

---

## 6. Open questions for you

1. Do step 0 and step 1 first, and measure (M1–M7) before starting the structural steps? **yes / no**
2. Is a closed page's place kept as a hole (reused when it opens again, compacted when quiet) acceptable, instead of giving every byte back at once? **yes / no**
3. Make rows for what the window shows plus a margin (§3.5), instead of the first 48 and doubling? **yes / no**
4. Keep reading the whole scene again as the fallback (saves, a scene that does not read in parts, `PLEAMAR_PARTS=off`)? **yes / no**
5. Change the disk cache format (a base file plus one file per page and per list) and let the old cache files be ignored? **yes / no**
6. A page's properties start at their written values each time it is attached (as in phase 1), rather than being kept across a detach? **yes / no**
7. Start shared templates (step 5) only if, after step 4, rows' instructions are still more than ~10 % of resident memory? **yes / no**
8. A change of the walking order that is not frame-identical in a film (a page's rule fired in another order than written, for instance) blocks the step until fixed, even if no one would see it? **yes / no**

---

## 7. Step 0 as built (2026-12-10, branch `give-back`)

Measured on the owner's design copy (ola, 960 972 instructions, 129 k properties), headless, `PLEAMAR_MEMORY=1` with `alloc-report`, read ahead off, a fresh disk cache each run, three saves 40 s apart (`hiscpu/idle.py`). All runs from one binary, the switches choosing the road:

| Run | idle Rss / Anon | after save 1 | after save 2 | after save 3 | live heap idle → after | reload peak live |
| --- | --- | --- | --- | --- | --- | --- |
| before (`PLEAMAR_SCENES_THREAD=off`) | 877 / 713 | 1126 / 962 | 1305 / 1141 | 1310 / 1146 | 532 → 534 | 1173 MB |
| scenes thread only (`PLEAMAR_SCENE_HEAPS=off`) | 899 / 736 | 1099 / 935 | 1073 / 909 | 1130 / 967 | 528 → 535 | 1175 MB |
| scenes thread + a heap per scene (default) | 913 / 750 | 972 / 809 | 981 / 818 | 974 / 811 | 532 → 534 | 1173 MB |
| final (`2b35f38`+: with (c), and the cache file written without a second copy) | 917 / 754 | 969 / 806 | 975 / 812 | 973 / 812 | 527 → 529 | 1168 MB |

What held the memory (each proved by a run, not by reading):
- **Not glibc, not the card's driver.** `glibc malloc` stayed at 31 MB in use and ~27 MB free kept; `/proc/<pid>/smaps` shows every MB of the growth in the region mimalloc names `[anon:mimalloc]` (736 → 930 MB with the thread alone).
- **Not delayed purging.** `MIMALLOC_PURGE_DELAY=0` changed nothing (917/901/958 against 935/909/967).
- **Blocks freed on a thread that does not own their page (§2.3.1, half of it).** mimalloc 3 (the crate's default) does give back pages of a thread that ended (a free into an abandoned page claims and frees it); what it keeps is a page **owned by a thread that lives on** (the watcher's, the logic's at start), where blocks freed from elsewhere wait on its list until that thread allocates there or collects itself. The scenes thread (reads, `prepare`, lets go, `mi_collect(true)` after each job; the render collects after a scene is let go) took ~200 MB of the ~430.
- **Pages shared by two scenes (the other half).** Read in the one heap, the new scene and the compiler's temporaries filled the holes of the pages the scene on screen, the render and everything else held; the old scene let go, those pages stayed, pinned by a few blocks of the new one. With each reading in a mimalloc heap of its own (`alloc_report::Arena`: the global allocator allocates in the thread's current heap, `mi_heap_delete` when its scene is let go), the rest went: **+59/+68/+61 MB over idle, 6–8 %**.
- `KEPT` did not hold this one (its 1.09 M instructions were over the 1 M cap already); it now also has `PLEAMAR_SCENES_KEPT_MB` (300), and a scene that could never be kept no longer carries its `prepared` copy.

The peak during a reload is unchanged (~1 170 MB live: the scene on screen with the render's ~550 MB, plus the compiler's ~625 MB). Left for later, by size: the rule nodes with their scopes held through pass 2 (~108 MB, freed at "rules"), the compiler's tables (stamps 27 MB, `let_props` 11 MB, ~65 MB in all), the `Vec` slack before `shrink`; and the cache store's buffer, which doubles as it grows (`scene_disk::to_bytes`). The file is now written from its parts, not copied into one buffer first: with (c) the scene's bytes twice were the reload's highest moment (1 211 MB), and are not now. (c) is done: what `prepare_readers` works out is worked out where a scene is compiled (`render::work_out_prepared`, in the scene's heap) and written in its cache file after it (`FORMAT` 3, the body is `(Scene, Option<Prepared>)`); a scene read back from the disk (a page opened, a list grown, a reload put back) brings it, said again of where the scene is now (`put_prepared` re-keys it by the scene's behaviors), instead of half a second of working it out. Checked by `a_scene_read_back_from_the_disk_brings_what_the_render_works_out_of_it`; not measured on ola's page openings. (d) `examples/scene-parts.rs` is not done.

## 8. Where the memory goes, measured (2026-12-10, branch `small-instr`)

Measured rather than estimated. The window: the owner's design copy in the rig (`hiscpu/idle.py`), headless, `alloc-report` build, `PLEAMAR_MEMORY=1 PLEAMAR_LET_GO=rows`. On this day that design reads to **1 094 635 instructions, 157 096 properties, 24 859 zones, 27 900 rules** (more than §7's 960 972). Idle: **598 MB live, Rss 1014 MB, anonymous 850 MB**. Two tools: `PLEAMAR_MEMORY=owners` (the render lets go of what it holds one owner at a time at rest and says what each took, then the window ends), and `examples/scene-bytes` (the same scene read alone, each list and each instruction kind let go in turn).

### 8.1 Live heap at idle, by owner (598 MB)

| Owner | MB | Per instruction |
| --- | --- | --- |
| **the scene** | **430** | 393 B |
| render: draw list (shape memo, plan, stretches kept, hidden, last frame) | 54 | 49 B |
| render: readers | 23 | |
| render: follows | 9.2 | |
| render: `z:` arrangement memo | 8.9 | |
| render: props, zone memo, name index, rule index, compose, onlookers, rule states, the rest | 31 | |
| everything else (text workshop, logic VM 4 MB, interned names 12 MB, prepared statics, fonts, wgpu) | 40 | |
| text layouts kept by the render | 0.35 | |

`PLEAMAR_MEMORY=1`'s own list of the render's parts said 46 MB; the draw list alone is 54 (its list leaves parts out).

### 8.2 The scene (430 MB), by part (`scene-bytes`; a node shared by two parts goes with the last let go)

| Part | MB | Notes |
| --- | --- | --- |
| `Instr` buffer (1.09 M × 64 B) | 66.8 | |
| `Solid` ×444 079, payloads | **173.2** | `Box<Shape>` 168 B (176 taken) + `Box<Color>` 96 B + nodes: ~390 B each |
| `Text` ×58 598, payloads | 40.5 | `Box<Style>` 312 B, `Box<Content>`, `Box<Point>` 64 B |
| `Fill` ×53 950 | 26.0 | `Box<Paint>` 160 B, light, border |
| `Shape` ×61 225 | 20.4 | `Box<Shape>` 168 B |
| `Group` ×53 950 | 8.9 | |
| `Opacity` ×152 048, `Transform` ×243 656, `TextFx`, `Clip`, `Field`, the rest | 17 | `Transform` is already `Kid`s: 3 MB for 243 k |
| zones (×24 859 × 544 B) + `under` 11.5 + `label` 5.5 + `active` 5.6 | 37 | |
| behaviours (`Bind` ×58 222: 17.9) | 24 | |
| rules ×27 900 (45 039 effects) | 9.1 | |
| props, facts, texts, types, translations, the rest | 11 | |

By block size: 613 840 blocks of 168 B (`Shape`, **113 MB** with the size class's rounding), 722 113 nodes of 40 B (34 MB), 450 935 of 96 B (`Color`, 43 MB), 61 311 of 312 B (`Style`, 19 MB). Inline expressions: in loose shapes 1.92 M leaves and 163 k trees; in colours 1.24 M leaves and 265 k trees — about nine in ten are leaves, which a `Kid` holds in its 8 bytes.

Type sizes (now locked by `the_scenes_types_do_not_grow`, `src/lib.rs`): `Instr` 64, `Expr` 32, `Kid` 8, `Transform` 56, `Content` 64, `Zone` 544, `Rule` 112, `Effect` 104, `Trigger` 56, `Behavior` 152, `Style` 312, `Shape` 168, `Paint` 160, `Glass` 480, `Point` 64, `Color` 96, `Light` 40, `Shadow` 224. (§2.1's `Instr` 72 and estimates of `Expr` 40 / `Shape` ~208 / `Color` 120 are not what the compiler makes.)

### 8.3 Resident but not live, at idle (Rss 1014 MB)

| Mapping | Rss MB |
| --- | --- |
| `[anon:mimalloc]` | 853 (598 live: **~255 MB held by the heap and not live**) |
| driver libraries (`libnvidia-*` ~90, LLVM 25, the rest) | 130 |
| `[anon]` (driver, glibc) | 40 |
| the binary | 25 |
| `/dev/nvidiactl` | 12 |

The 255 MB the heap holds over what is live is the biggest single item after the scene. Most of it is the compiler's: the scene is read in a heap of its own (step 0), its blocks among the holes its compiler's temporaries left (peak 770 MB while reading), and nothing else ever allocates there. Packing the scene after compiling (written and read back into a new heap, `scene_disk`) took 127 MB off the anonymous memory at "scene read", but the scene read back was 47 MB **bigger** live than the one compiled (something shared when compiled is not shared when read from bytes — which also means every warm start costs that) and the reading's peak rose by 325 MB; not kept (patch parked).

### 8.4 The 4.4 M-instruction design (the owner's own, 2026-12-10)

4 425 048 instructions, 715 114 properties. Live at rest 1 680 MB: **the scene 1 124 MB (254 B an instruction)**, draw list **210 MB** (47 B an instruction), readers **128 MB**, `z:` memo 34, follows 34, props 27, zone memo 16, rule index 11, the rest ~49, other threads 67. Reading it peaks at 2.4 GB live. The engine of `c3ffd19` and the one before it (0.10.78) both settle there (Rss 2.14 GB against 2.60 GB, a reload right after start, four minutes, no thread spinning).

### 8.5 What is left, ranked by measured gain on the 1.09 M design

1. **Heap held over live, ~255 MB Rss**: the scene heap's holes (§8.3). Pack after compiling, but find first why a scene read from bytes is 47 MB bigger than compiled (the same fix makes warm starts smaller), and stream it (drop the compiled one before reading back) so the peak does not rise.
2. **`Shape`'s `Expr`s → `Kid`** (1b): 168 → 48 B for 614 k boxes: **~75 MB** (−113 + ~8 of new nodes, hash-consed). Mechanical (~130 sites: compiler, stamp, figure, the Rust scenes, lib); the cache `FORMAT` goes up. Parked half-done.
3. **`Color` → `[Kid; 3]`** (24 B, inline in `Solid`): 451 k boxes of 96 B: **~35–40 MB**, and every `Style`/`Paint` 72 B smaller.
4. **The render's draw list, 49 B an instruction** (54 MB; 210 MB on the 4.4 M design): `u32` orders, sparse memos (1c). On the big design it is the second owner after the scene.
5. **Readers** (23 MB; 128 MB on the big design): CSR instead of `Vec<Vec<u32>>`.
6. `Style` shared (`Arc`, 61 k × 312 B: ~15 MB), `Paint` shared (54 k × 160 B: ~8 MB), `Instr` 64 → 48 (`Solid.alpha`, `Opacity`/`Fade`, `Image.alpha` as `Kid`; Text's anchor/measure boxed): ~17 MB.

Together 1–6 are ~200 MB live (+ up to ~250 MB Rss from 1). The design's own size is the larger lever: 254–393 B an instruction means 4.4 M instructions cost 1.1 GB whatever is shrunk here, so shared row templates (step 5) or rows made for the window (§3.5) decide the big design.

### 8.6 Compacted (2026-12-10, branch `compact`, from `instances` ad9a258)

Measured with ola's switches (`PLEAMAR_LIVE_VALUES=1 PLEAMAR_LET_GO=rows PLEAMAR_SCENES_THREAD=off`), the owner's design copy as it is today (637 900 instructions checked; in the long-chat rig it reads 519 k → 627 k → 843 308 instructions as the chat's rows grow 16 → 64 → 160), window at rest after 300 messages (`rep.sh`, Rss / anonymous):

| Step | Commit | Rss / anon at rest | Notes |
| --- | --- | --- | --- |
| before | ad9a258 | 1489 / 1324 MB | |
| A. `Shape`'s expressions → `Kid` | 6c30d7b | 1327 / 1164 | `Shape` 168 → 48 B; `Zone` 544 → 424 |
| B. `Color` → `[Kid; 3]`, inline in `Solid` (alpha a `Kid`) | 77c5b87 | 1316 / 1153 | `Color` 96 → 24, `Style` 312 → 240, `Shadow` 224 → 152; `Instr` stays 64 |
| D. draw list's plan: `u32` places, no emitter counts without emitters | 2c48ae3 | 1318 / 1153 | 20 → 8 B an instruction (~10 MB live at 843 k); not seen in Rss |
| all, size locks updated | aa7f65e | 1290 / 1125 | a second run of the same code: ±30 MB is the rig's noise |

Frames identical to ad9a258 (films of `branch_stamp`, `lazy_branch`, `stamp-chat`, ola's factory design and the owner's design, byte for byte); `--check` counts identical on both designs. `--check` peak, warm cache: 416 → 376 MB (owner's), 275 → 272 MB (factory); cold, 561–575 → 473–544 MB; CPU time the same (6.3 s vs 6.1 s, three runs each). Cache `FORMAT` 7.

The window at rest after the last step (843 308 instructions), `PLEAMAR_MEMORY=owners` taken at rest after the last reading: **888 MB live, 1105 MB anonymous (217 MB held over live)**. The scene 365 MB (435 B an instruction), **the scenes kept to give back 283–290 MB**, readers 53, draw list 43, render props 18, follows 12, `z:` memo 7.5, zone memo 5.8, rule index 5.5, other threads and statics 67.

What did not pay, or was not done:
- **The kept scene is the largest thing after the scene itself.** `PLEAMAR_SCENES_KEPT=0` takes the window at rest from 1153 to 942 MB anonymous (−211). The one kept is the 627 k-instruction scene from before a reload, kept under `PLEAMAR_SCENES_KEPT_MB` (300) because `scene_bytes` reckons 420 B an instruction (263 MB) where it measures ~460. Whether ola keeps one is a choice for ola (the switch), not changed here.
- **C, the heap held over live (217 MB at rest; 346 MB right after a reload, 486 live / 832 anon):** a heap per reading also with the scenes thread off did not help at rest (1169 vs 1153 MB anon); the scenes thread on settles the same (1142). Packing the scene after compiling (§8.3) is still the road; not done.
- **Readers (53 MB):** exact-capacity lists changed nothing (53.33 MB): it is the transitive closure itself (who reads each fact and property, through the binds), not slack; CSR would save only the list headers (~7 MB) and the lists grow in place when a prototype is attached (`attach_range`). Not done.
- E (the scenes thread growing as rows grow) not looked at.

### 8.7 What the heap held over live, found (2026-12-11, branch `mem2`, from `86de6e1`)

Long-chat rig (`rep.sh`: the owner's design copy, 300 messages with pieces 31 32 21, a file touched after start, at rest 80 s later), ola's switches, `PLEAMAR_SCENES_THREAD=off`. Rss / anonymous; two runs of the same code differ by up to ±25 MB.

**What it is.** `PLEAMAR_MEMORY` now also says mimalloc's pages (`mi_heap_visit_blocks`: blocks made ready, in use, free in them, by block size). At rest: 876 MB in pages, **801 MB in blocks used, 75 MB free in them** (447 pages under a quarter used, most in the 192, 448 and 640 B classes); live by the bytes asked 753 MB (the rest of "used", ~48 MB, is size classes rounding up); glibc's malloc 32 MB in use and 23–26 free kept, `[anon]` 37–40 MB in all (`malloc_trim(0)` after each collect took it to 37: not kept). So §8.6's "217 MB held over live" was the size classes (~48), free blocks in pages (75), the C libraries' malloc (~58) and the card's driver — and **huge pages**: on this machine `transparent_hugepage/enabled` is `always` (`khugepaged/max_ptes_none` 511), and **504 of the 887 MB** of `[anon:mimalloc]` were 2 MB pages. A 64 KB page of blocks touched makes the 2 MB around it resident, and `khugepaged` puts back together, as the window lives on, every 2 MB that a purge had freed in parts.

| Run | Rss / anon at rest | `--check`, empty cache, CPU (factory · owner's) |
| --- | --- | --- |
| `86de6e1` | 1106 / 942, 1102 / 937 | 3.48 · 5.86 s (4 runs, medians) |
| no huge pages anywhere (`MIMALLOC_ALLOW_THP=0`, or the heap told `MADV_NOHUGEPAGE` from the start) | 1039 / 875, 1037 / 873, 1038 / 873 | **3.67 · 6.30 s (+6 %)**: the compiler's walks miss the TLB more |
| `PLEAMAR_HUGE_PAGES=off`: huge pages for the first reading only | 1042 / 878 | as `86de6e1` (later readings +6 %) |
| **default now: huge pages only while a scene is read** (`c647bbd`) | 1045 / 883, 1070 / 905, 1035 / 869, 1047 / 883 | 3.27 · 5.33 against 3.30 · 5.38 (3 runs each, interleaved) |

The heap's own mappings (`[anon:mimalloc]`, read from `/proc/self/maps`) are told `MADV_HUGEPAGE` before each reading (`read_on_scenes_thread`) and `MADV_NOHUGEPAGE` after each `collect`; the process is not (`PR_SET_THP_DISABLE` would go on to every program the window starts). The first reading is as the system has it. Some 50 MB at rest; and at rest `khugepaged` no longer fills the heap's holes back, which the 80 s of the rig do not show (the owner's window lives for hours). Where the system does not make huge pages by itself (`madvise` or `never`), nothing is told.

**The kept scenes** (`PLEAMAR_SCENES_KEPT`, same rig, file put back as it was, then touched again: two returns to a state seen before):

| `KEPT` | at rest | a return to a state seen before (files changed → on screen) |
| --- | --- | --- |
| 2 (default) | 1035 / 869 | given back: 465, 450 ms |
| 1 | 1062 / 897 | given back: 456, 474 ms (the rig keeps only one) |
| 0 | **820 / 655 (−215)** | read back from the disk cache (545–564 ms): 1067, 1017 ms (+~570 ms) |

A change to a state not seen before is compiled whatever `KEPT` says (5.8–8.6 s here). Default not changed.

**Where the window's memory is at rest** (`alloc-report` build, `PLEAMAR_MEMORY=owners PLEAMAR_MEMORY_AT=75`; Rss 1062, anonymous 884, live 753 MB):

| Owner | MB live |
| --- | --- |
| the scene on screen | 272 |
| its origin: `prepared` kept to give it back fast, inputs | 25 |
| the scene kept to give back (`KEPT`) | 292 |
| render: draw list (shape memo 9.7, hidden/plan/glass 10, stretches 3.4, …) | 40 |
| render: readers | 29 |
| render: props 9.8, follows 7.2, `z:` memo 5.7, name index 4.7, rule index 3.5, zone memo 2.8, onlookers 2.3, compose memo 2.2, rule states 1.7, the rest 3 | 43 |
| other threads and statics (text workshop, logic VM, 12 MB of interned names, fonts) | 50 |
| heap, not live: size classes ~48, free blocks in pages 75 | ~123 |
| glibc's malloc (the C libraries), the card's driver `[anon]` | ~40 Rss |

The scene by part (`scene-bytes`, the design alone: 637 900 instructions, 113 470 properties, 247 MB live): `Instr` buffer 38.9, `Solid` payloads 39.9, `Text` 33.2, `Fill` 8.2, `Shape` 5.6, the other kinds 9.7; `prepared` 24.7; behaviours 17.5 (`Bind` ×45 701: 14.3); zones 18.9 (`under` 6.7, `label` 2.9, `active` 2.9, the list 5.3); rules 4.1; props 3.5, facts 2.4, types 1.9, texts 1.3, translations 0.9; nodes shared between parts, freed with the scene, 21.6; statics left after it 36.4.

Next, by size: the kept scene (the owner's choice, above); free blocks in pages (75 MB, small classes the compiler's temporaries leave half empty: a reading's temporaries in a heap of their own would take them); `prepared` kept with the scene on screen (25 MB, only to give it back half a second faster).
