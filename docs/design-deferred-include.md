# Design: a page loaded only while it is open (`include … while`)

**State: phase 1 done**; **a row's heavy branch is made only in the rows whose record shows it** since 2026-12-10 (branch `row-branch`, section 13); (`include … while` sleeps, and the compiler keeps the page's names inside it: section 9); **a closed page is not made** since 2026-12-10 (branch `let-go`: the scene is read again with it when it opens and without it after its `keep`, section 12); phase 2 as planned (places set aside, unloading in place) not started, see section 10. From pleamar#153: Vitreus's Settings, included in its bar's scene, is 6 812 of the scene's 24 451 properties and about 105 MB of the process's PSS. That is 407–409 MB with it and 298–308 MB without it (AMD), or 725 → 535 MB (natepayn3's NVIDIA), open or closed. The ask: build such a page when it opens, and let it go a while after it closes.

## 1. What a property costs (measured)

A made-up settings panel: sections of rows, each with a background lit on hover, a label, a value, a switch with its spring and a slider with its own. That gives 7 040 properties, 10 648 instructions, 3 520 rules and 3 520 zones. It was measured on the RTX 2060 PC with `examples/scene-memory.rs` (Rust's heap after reading the scene, by size of allocation), `PLEAMAR_MEMORY=1` (with the `alloc-report` feature: the heap at the scene read, the first frame and at rest, plus the render's own parts), and the running process's `smaps_rollup` (a film, no compositor).

| | exp.12 | `exp2-mem` |
| --- | --- | --- |
| Heap once read | 30.3 MB (4 514 B a property) | **12.5 MB** (1 868 B) |
| `size_of::<Instr>()` | 1 440 B | **400 B** |
| `size_of::<Style>()` | 872 B | **312 B** |
| Running: PSS / anonymous | 85.6 / 50.6 MB | **75.2 / 39.4 MB** |
| Same, empty scene | 57.6 / 22.6 MB | 57.7 / 22.6 MB |
| Reading it | 116 ms | 116 ms |
| First frame (median of 15) | 287 ms | 281 ms |

Where it went in exp.12: 25.7 of the 30.3 MB were seven lists. Every instruction took as much room as its biggest kind: a text's style held 580 bytes of colours only `markdown:` uses, and a glass took 480 bytes inline. On top of that, a list that doubles while it is read kept up to twice its room. The render's own parts were small: the drawing (elements, shapes, each shape's memo, stretches kept, the frame before), the zones, the properties and what the last drawing read came to **2.4 MB** in all. What remains once read in `exp2-mem`: the instructions (4.3 MB), the zones (552 B each, 1.9 MB), the rules, and the expressions' boxes (32 B each, 2.2 MB).

**What this panel does not explain:** Vitreus pays about 15 KB a property, four times this panel even before the cut. Its scene was asked for. The likely rest is what its pages draw: pictures and icons decoded, text laid out (each text's lines, kept by the text workshop), and the logic's own data. Those are measured with `PLEAMAR_MEMORY=1` on its scene before going on (phase 3).

The general cut (`exp2-mem`) helps every scene, open or not: about 1 KB less per instruction. Deferring a page saves what is left of it, and more for the parts this panel does not have.

## 1b. Vitreus itself (measured)

`natepayn3/Vitreus` at `2c8cda4`, its bar's scene and its Luau only, inside pleamar. It ran as a client of a headless pleamar-wm on the RTX 2060, with a fresh HOME. Its `run:` programs could not start (an empty `PATH`) and its D-Bus services were turned off (no bus), so nothing of the system answered it. Sampled 25 s in, after pleamar gives back what reading the scene used (`release_memory`).

| | with Settings | without (the `include` commented out) | Settings |
| --- | --- | --- | --- |
| scene | 24 460 properties, 70 753 instructions | 17 658, 51 233 | 6 802, 19 520 |
| exp.12: PSS / anonymous | 471 / 414 MB | 379 / 326 MB | **92 MB** |
| `exp2-mem`: PSS / anonymous | 384 / 331 MB | 325 / 272 MB | **59 MB** |
| `exp2-mem`: heap once read | 163.7 MB | 117.1 MB | 46.6 MB |
| `exp2-mem`: heap at rest | 182.4 MB | 131.7 MB | 50.7 MB |
| render's own parts | 5.5 MB | 4.5 MB | 1.0 MB |
| Expressions' nodes (32-byte boxes) | 3 627 101 (110.7 MB) | 2 538 428 (77.5 MB) | 1 088 673 (33.2 MB) |

- The general cut alone takes **87 MB** off the bar with Settings (−18 %), and Settings' own cost goes from 92 to 59 MB.
- Its absolute PSS is not the author's 407/303 MB: there is no compositor, card or services of his here. The difference with and without Settings is comparable, and it is near his (92 MB here against his 104, 725 → 535 MB on NVIDIA).
- **What Settings costs is its compiled scene**: 46.6 of its 50.7 MB of heap, against 1 MB for the render's parts. And its compiled scene is mostly **expressions**: about 160 nodes for each of its properties, 56 for each instruction. They are written inline, as Vitreus does throughout (`at: floor(lx + 424 * pu + 0.5), floor(lry + (lr * 44 + 4 + 9) * pu + 0.5)`), and copied once more for every turn of a `repeat` and every use of a component.
- Each node is an allocation of its own: 32 bytes asked for, 48 taken by glibc. Over the 3.6 million nodes of the whole bar that is about 174 MB of resident memory, close to half the process. This is where the ~15 KB a property goes.
- `let`s are not the culprit: one of more than 8 nodes is already worked out once, as a property (`computed_once`).

What would cut it, for every scene (not done here: it touches every expression the language makes):

- **Each expression flat**, its nodes in one list (one allocation, about 12 bytes a node) instead of one box each: the bar's 3.6 million boxes would be some 70 000 lists. Estimated: 174 MB → about 45 MB, evaluated as fast or faster (no pointers to follow).
- Or, smaller, **leaves inline**: a constant, a property or a fact kept in its parent instead of in a box of its own (most of a tree's nodes are leaves).

**Leaves inline is done** (`Kid`, 2026-11-14): Vitreus's boxes 3.63 → 1.45 million, PSS with Settings 386–413 → 286 MB, and a frame's putting together 15 % faster. The flat form would take the rest. Either goes before or with phase 2 of this design: a page unloaded no longer holds its expressions, but every scene pays them while it is open.

**Each tree in one block: tried and parked** (branch `exp2-flat`, `acc2850`, on exp.15). The same `Expr`, but each expression the compiler reads is moved, once read, into one allocation of its nodes side by side (a child points inside its parent's block), and the old boxes are freed. Evaluation did not change a line. Measured on the RTX 2060 against exp.15, alternating builds:

| | exp.15 | `exp2-flat` |
| --- | --- | --- |
| Vitreus's 32-byte boxes | 1.45 M | 340 k (the rest: nodes the compiler makes outside `expr`: components, colours, opacity products) |
| Vitreus with Settings: PSS / anonymous | 285–288 / 228–230 MB | 274–275 / 217–218 MB (−12 MB, −4 %) |
| without Settings: PSS / anonymous | 257–259 / 200–202 MB | 250 / 192–193 MB (−8 MB) |
| heap once read | 115.9 / 84.7 MB | the same (the same bytes in fewer blocks) |
| reading the scene (`--check`, median of 9) | 1 572 / 1 082 ms; the 7 040-property panel 115 ms | **1 651 / 1 143 ms; 121 ms (+5 %)** |
| putting a frame together, 7 000 rows moving | 7.14 ms | 6.79 ms (−5 %) |

It was estimated at 15–20 MB and gave 8–12. It was parked: a scene read 5 % slower is felt at every start and every save, and the rule for this work is that nothing gets slower. To get the rest without that, the compiler would have to build each expression in its block from the start instead of moving it there (more work, and touching every place that makes nodes).

## 2. Syntax

```plm
include "pages/settings.plm" while panel == settings
include "pages/settings.plm" while panel == settings keep 30s
```

- **`while EXPR`**: the page is there while it holds. The expression is read like an `open:` (facts, properties, lets of the scene). It may not read anything of the page itself.
- **`keep DURATION`**: how long it stays after the condition stops holding (default 10 s). Opening it again in that time is instant. `keep forever` builds it the first time and never lets it go (only the first opening is paid).
- It goes wherever an `include` goes: at the top of a scene or inside a `group`. A page may include others, plain or with their own `while`. The file is a `part` as today; nothing in it changes.

## 3. What is deferred, and what is not

**Deferred** (built when the page loads, let go when it unloads):
- what it draws (its instructions, the components and `repeat`s it unfolds);
- its properties (springs, `prop`s, a zone's hover and pressed);
- its zones;
- its rules (pressed, dragged, keys, `every`, events heard inside it);
- its behaviours (`follow`, `wave`, `blink`…), its gestures and layer claims, and its `let`s;
- what the render keeps for it: its texts laid out, its glyphs (the atlas lets go of what nothing draws), the pictures only it shows.

**Not deferred** (lifted to the scene, always there, cheap): its `fact`s, its live `text`s (a field's words), its `model`s, its `event`s and `signal`s, and its image declarations (the picture is read only when drawn). That way the logic writes them while the page is closed, and opening it shows the state of now. This is what the issue asks for, and it is what a part's `fact` already is: the scene's.

A page loads with its properties **at their written values**: a scroll or a half-open drawer inside it starts again. What has to last goes in a fact or a live text, as everything that crosses the boundary already does. Keeping a page's properties alive across an unload is left out on purpose: that would keep what we want to free.

## 4. What sees what

**From outside, nothing of the page is named.** No property, zone, `let` or component of it can be read or written from outside, including by a rule, another page, the `while` itself, a `show:`, a `--say … press` or an `import scene`. The compiler says so where it is read:

```
settings.plm:12:9: 'wifi_row.hover' lives in the page `pages/settings.plm`, which is there only
while `panel == settings`: tell it with a fact, or listen to one of its events.
```

**The page sees the whole scene**: its facts, its properties, its lets, its components. It may write the scene's facts and properties and emit events, because the scene is always there.

So the only way into a page is the scene's own boundary: facts, live texts, models and events. These are exactly what survive its unloading.

## 5. When it is not there

- **An event to an unloaded page is not heard.** Its rules are not there; nothing is queued for it. It is the same as a surface that is closed today (its copies asleep, `Span`). A page that has to know something when it opens reads it from a fact, which is there.
- **The logic** names no zones or properties (only facts, texts, models and events), so nothing in it breaks. An event it emits that only the page listens to goes nowhere, as above.
- **An agent** (`describe`, `press`, `wait`): the page is not on screen, the same as a closed popup: `? there is nothing called 'save' on screen`. A `wait` on one of its names waits until it is there.
- **A screen reader** (AccessKit): its nodes are not in the tree. When it loads they come in one update (a diff), and they go the same way. Their node ids are their zones' places, which stay the same across unloads (section 7), so a reader that kept a node finds the same one when the page comes back.

## 6. Opening it for the first time

Measured on the PC (exp.12 and `exp2-mem` alike): reading the whole 7 040-property panel takes **116 ms**, against 5 ms for an empty scene, about 16 µs a property. A page compiled alone, in the scene it lives in, should cost about the same per property:

| | estimate |
| --- | --- |
| compiling a 7 000-property page | ~110 ms on that CPU |
| putting it in place (its lists, its zones, the render's indexes) | a few ms |
| its first drawing | as a frame where everything changed: some ms on this panel |
| laying out its texts | in the text workshop, off the render's thread: they appear as they are laid out, as at a scene's start |

So a first opening of Vitreus's Settings would be about **one or two frames late at 60 Hz** (120–150 ms), plus its texts coming in. After that, within `keep`, it is instant. Two ways to hide it, both later and both optional:
- **Read ahead:** the page's source is compiled on another thread when the logic sets a hint (`prefetch settings`), for a menu about to open.
- **When idle:** compiled once the render has been at rest for a while, and kept compiled but not put in place (only its instructions, not the render's parts). That gives back part of the saving.

The page's source is kept (a few KB) so that it is not read from disk again, and so that a page saved while closed is the new one when it opens.

## 7. How it would be built

The render reaches a scene's things by their place in its lists: an instruction's index (`Zone::at`, `Span`, `skip`, each shape's memo, the stretches kept), a property's, a zone's (AccessKit's node ids too), a rule's. Those places have to stay put while a page comes and goes.

1. **Places set aside.** The scene is compiled whole once at start, to check it and to give every page its places in each list: properties, zones, rules, behaviours, texts' facts. A page's places stay its own across unloads. Its compiled form is then dropped, except its boundary (section 3).
2. **Its instructions in a list of their own.** The scene's instructions keep, where the page is included, one `Instr::Page(k)`. Composing goes into page `k`'s list when it is loaded and skips it when it is not, as `skip` does now for a closed copy. An instruction's place becomes (page, index) where it is kept (`Zone::at`, spans, shape memos, stretches). Of everything here, this is what touches the most code.
3. **The rest in place, empty when unloaded.** Properties are 16 bytes each (`Animated`) and are kept as they are; their springs are not run. Zones and rules unloaded are an empty entry (`Option<Box<Zone>>`), so 8 bytes instead of 552.
4. **Loading** compiles the page alone against the scene (its names, components and lets), with the places it was given. It checks that it gives the same counts. If they differ (the file was saved while closed), the whole scene is reloaded, as a save does today. Then it fills its places and tells the render, which drops its memos for those places.
5. **Unloading**, `keep` after the condition stops holding, empties those places and drops what the render kept for them. That includes what the text workshop laid out for its texts and the pictures only it draws.

## 8. Phases

| # | What | Gives | Risk |
| --- | --- | --- | --- |
| 0 ✅ | The general cut (`exp2-mem`): small instructions and styles, lists without spare room | every scene, ~1 KB less an instruction; the panel 30 → 12.5 MB | low: the same frames, a size test |
| 1 ✅ | `include … while` that only **sleeps** (rules and drawing skipped, as a closed copy's `Span`), plus the compiler's rule of section 4 | the CPU of a closed page; the language and its errors settled | low: it reuses what closed copies already do |
| 2 | **Unloading**: places set aside, a page's instructions in their own list, zones and rules emptied, load and unload with `keep` | the memory of what the page holds (on the panel, most of its 12.5 MB) | **high**: every index into the instructions; tests open, close and reopen pages with films, the agent's tree and AccessKit's |
| 3 | What the render keeps for a page (laid-out texts, glyphs, pictures), measured first on Vitreus's scene | the rest of Vitreus's 105 MB | medium: who else uses a laid-out text or a picture |
| 4 | Reading ahead (`prefetch`) and compiling when idle | a first opening without a late frame | low |

Risks along the way:
- An index missed in phase 2 draws or presses the wrong thing. Anything kept by instruction index in the render (zones, spans, `skip`, shape memos, kept stretches, `z:` arrangements) has to become page-aware at once, behind the films that compare a page opened, closed and opened again with one never closed.
- A page whose `while` flips often (a hover) loads and unloads all the time. `keep` covers it, and a page under a second old is never let go.
- Hot reload: a page saved while closed loads its new version, or the scene reloads if its counts changed. Saving while open reloads the scene as today.
- `screens: each` copies and `repeat` inside a page: each copy is a page of its own, or the page is one for all copies. To be decided in phase 2; phase 1 treats a page in a copy as part of that copy.

## 9. Phase 1, as built (`exp2-include`)

- **Syntax** as in section 2: `include "pages/settings.plm" while panel == settings [keep 30s | keep forever]`. `keep` is read and kept (`Page::keep`); while only sleeping it changes nothing.
- **Where the page is.** The include is put in place as always, between two marks: the `include` line, which carries the condition, and a bare `include` where the part ends (one no one can write). In the drawing pass the first mark notes how long the instructions, behaviors and rules are, and the second one makes the page's spans of them (`Scene::pages`, as `Scene::spans` for a monitor's copy). A page inside a copy per monitor is one page per copy, with its condition read in that copy. A loose `clip` in a page holds until its end, so that what is skipped is whole. Each edge of a page gets an instruction that does nothing (a transform that moves nothing and its end): a zone stands at the place of the instruction after it, so without them the button written just before the page —the one that opens it— stood at the page's first place and slept with it, and the page's last zone stood outside it.
- **Asleep**: while its condition does not hold, its instruction span is skipped by the drawing (`draw.skip`) and is absent for the zones, the agent and the screen reader (`absent`, `gone`), its behaviors do not run (they catch up when it wakes, as a copy's), and its rules are not looked at (`asleep_rules`).
- **Section 4 in the compiler.** Before reading, each file is known to be a page's or not (the files between its marks, its own includes too). What a page declares that is not its boundary —props, zones, measures, `let`s, components— is noted as its, and reading one from outside the page (its condition too) is an error, said where it is read. Checked where a name is resolved to a property, a `let` or a zone, and where a component is used; in a copy of a component, by where the copy is placed (a component of the scene used both in the page and outside it is fine: each copy's names are its own). Vitreus with `include "pages/settings_panel.plm" while panel == settings or ds > 0.001` (the `or ds` keeps the drawer's fade-out) loads as it is: nothing outside its Settings names anything of it.
- **Measured** (RTX 2060, headless, Vitreus `2c8cda4` with `run:` and D-Bus off; exp.15 and this branch alternating, 7 rounds for memory and CPU, 11 for reading):

| | exp.15, plain include | this branch, `while` |
| --- | --- | --- |
| PSS / anonymous, Settings closed | 283–310 / 225–252 MB | 282–310 / 225–252 MB |
| the same, opened (`fact panel 6`) | 287–314 / 227–254 MB | 287–316 / 228–256 MB |
| CPU over 10 s of a pointer along the bar, closed | 2 060–2 200 ms (mean 2 130) | 1 970–2 070 ms (mean 2 023, −5 %) |
| reading the scene: CPU (median) · instructions | 1 543 ms · 8.674 G | 1 582 ms · 8.851 G (+2 %: its names checked) |

  A scene without a `while` reads as on exp.15: the same instructions (Vitreus with Settings 8.674 / 8.677 G, without 5.996 / 5.996 G, the 7 040-property panel 0.590 / 0.590 G, counted with `perf_event_open`), CPU within 0–10 ms. Seventeen scenes film the same frames. Memory does not change, as expected: sleeping frees nothing. The CPU saved is small on Vitreus because it already gates its Settings by hand (its rules say `while panel == settings`, its drawing is hidden); a scene that does not gets more. Opening is instant (nothing to build).

## 10. Phase 2: what was learned before starting it

- **A first opening would not be 120–150 ms.** Section 6 estimated it from the made-up panel (16 µs a property). Vitreus's Settings adds **about 470 ms of CPU** to reading the scene on this PC (1 543 against 1 074 ms, with and without it; 2.7 G instructions): 70 µs a property, its expressions being written inline and unfolded by `repeat`s and components. Compiling the page alone would cost about that, so a first opening would be some 30 frames late here (less on the author's CPU), and every opening after `keep` ran out.
- **Compiling a page alone** is what this compiler is least made for. A scene is read in three passes over the whole tree (declarations; `let`s and layers; drawing, with rules gathered and read at the end), and the page's drawing depends on the state at its include: the scopes (a copy per monitor's, a component's), the transforms and clips it is under, the `z:` parents, the `let`s read so far (a group does not keep its lets: the page reads whatever is loose before it), the components, colours and springs. Two ways:
  - **(a) Read the whole scene again** on another thread when the page opens, and take its part (its instructions moved to their own list, section 7, step 2). Simple to get right, but the opening is as late as reading the scene: ~1.6 s here.
  - **(b) Keep what the page needs at its include** (a snapshot of that state, the page's syntax and the `let`s it reads) and compile only it: ~0.5 s here. The snapshot is kept in memory, and it is a new way into the compiler that every statement has to respect.
- Either needs section 7, step 2 (a page's instructions in a list of their own, every index into the instructions made page-aware), which is the riskiest part of all.
- **What it would free**: Settings costs 24–28 MB of PSS here, ~59 MB in the author's session.
- So before phase 2: decide whether a late first opening (~0.5 s, then instant within `keep`) is worth ~25–60 MB, or go first for reading ahead (phase 4: compiled on another thread when a hint says it is about to open), or make a property cheaper to compile and to keep (which also helps every scene).

## 11. Reading a scene: where the time goes (`exp2-read`)

Before unloading pages (phase 2), reading a scene had to get cheaper: a page compiled when it opens costs what it costs to read. Profiled on the RTX 2060 PC with a sampler of its own (`perf_event_open`, cycles with call chains, a build with frame pointers; there is no `perf` there) on `pleamar --check` of Vitreus's bar (exp.16):

- **Almost all of it is the drawing pass.** `PLEAMAR_TIMING=1` now says it: pass 0 (declarations) 14–19 ms, pass 1 (`let`s, layers) 20–24 ms, **pass 2 (drawing) ~1 000 ms**, zones 17 ms, rules 31 ms. Before compiling, reading the files (tokens, includes) is ~7 %, and checking the Luau 2 %.
- **Why 70 µs a property, against the made-up panel's 16:** not a cost per property, but how much expression each one carries. Vitreus writes its expressions inline (`at: floor(lx + 424 * pu + 0.5), …`) and unfolds them by `repeat`s and components: ~148 expression nodes a property (3.6 M for 24 460, section 1b), against ~10 in the panel. Per node, Vitreus is cheaper.
- **Where a node's cost went** (share of the samples, exp.16): hashing names, 13–14 % (SipHash, for every name read, through each scope's aliases and the scene's maps); **working out every operand's name twice**, ~8 %: once to read it and once more to ask whether it is an enum one may not add to (`no_arithmetic`); allocation, ~15 % (malloc, free, copies); printing each big `let` with `{:?}` to find whether it was already computed once, ~3 %; noting every name read for the editor even when nobody asked, ~4 %; cloning a `let`'s tree into every place it is read, ~5 %; constant folding, ~3 %; a scope copied when something is declared in it after a rule kept it, ~3 %.

**Cut** (all of it the same compiled scene: a hash of everything the compiler makes —instructions, rules, behaviors, zones, props, facts, texts, surfaces, `z:` blocks, pages, spans— is the same for all 387 scenes of `tests/`, `examples/` and Vitreus, against exp.16):

1. The compiler's maps hash with Fx (the hasher rustc uses for the same job) instead of SipHash. Their keys are the scene's own names, and nothing depends on their order (the default one already changes each run).
2. An operand just read as a value keeps the scene's name it was worked out to, and the enum check uses it instead of working it out again. This only covers the scene's names: a component's parameter or a turn's own is worked out as before (most of Vitreus's operands are such, so this gives back only part of those ~8 %).
3. A big `let` computed once is found by its tree (`Expr::same`, `Expr::same_hash`: the same as its `{:?}` says, a number by its bits) instead of by printing it.
4. The names for the editor (`declared`, `used`) are noted only when the editor asks for them (`index`).
5. `resolve` builds a copy's marked name in a scratch string, and the name without the mark only when it is needed.

| | exp.16 | `exp2-read` |
| --- | --- | --- |
| Vitreus with Settings: instructions · cycles | 8.68 G · 5.14 G | 6.52 G · 4.13 G (−25 % · −20 %) |
| the same, wall (median of 11) | 1 601 ms | 1 301 ms (−19 %) |
| without Settings: instructions · wall | 6.00 G · 1 104 ms | 4.40 G · 881 ms |
| the 7 040-property panel: instructions · wall | 0.59 G · 116 ms | 0.44 G · 101 ms |

**Running is the same.** Seventeen scenes film the same frames as exp.16. Putting a frame together with 7 000 rows moving: 7.08–7.29 ms on exp.16, 6.88–7.06 ms here. Vitreus with a pointer going along its bar for 10 s: its render thread runs 3.83 G cycles on exp.16 and 3.76 G here (IPC 2.1 both; 1.4 % more instructions, since it starts sooner and draws a few more frames in the same window). Its PSS once read is 285–310 MB on exp.16 and 271–278 MB here: less of the compiler's leftovers stays behind.

**What is left, and would take more:** pass 2 is still ~1 s on Vitreus. The rest is spread: the scope alias walk in `global` and the enum check for a component's parameters (~6 %, kept as it was, for which names count as an enum must not change), cloning `let` trees into each use (sharing them would change `Expr`), the scopes copied on declaring, tokenizing. Reading pass 2 of the copies per monitor in parallel would not help Vitreus (one copy) and the compiler's state is not made to be shared.

## 12. A closed page is not made: by reading again (2026-12-10)

Phase 2 (section 7) makes every index into the instructions page-aware: the riskiest change of all. The rows of a big list already have a proven road that changes nothing of how places work: read the scene again, on the reload thread, and carry what has a name (`design-rows-made.md`). Pages now take it too (`from_file::let_go_and_grow`, `rows::page_left_out`, the compiler's `group`).

- **Left out.** A reading from a file leaves out every page whose condition did not hold when it was asked for (at start: all of them). Its marks stay, with its condition (`Scene::pages`, `out`, and its spans empty) and, of what it holds, only its **boundary** (section 3): its `fact`s, `model`s, `event`s, `signal`s, live `text`s, `image`/`shader` declarations, `font`s and `service`s, read where they are written. Everything else —what it draws, its props, `let`s, zones, rules, behaviours, components, the rows of its lists— is not read at all. Section 4's rule (nothing outside names the page's things) is what makes that safe; the compiler already enforces it.
- **Made when it opens.** The render looks at each page's condition every round (`holds`, in any copy per monitor). One left out that holds is asked for at once: the scene is read again with it, on the reload thread, nothing waits, and it is put in place as a scene with more rows is (`rows.grown`: what has a name carries on, the workshop is kept, the compiler's layout sums settled before its first frame). The scene in place keeps running meanwhile; the page appears when the reading comes. A reading of that combination of pages kept on disk is read back from there (the cache key carries which pages are in: `rows::asked`, `page:N`).
- **Let go after its `keep`.** A page made whose condition has not held for its `keep` (10 s by default; `keep 30s`), and that has been there a second at least, is let go by reading again without it, while nothing is held or dragged. `keep forever`: made the first time it opens, never let go.
- **What is made always.** A page inside another page goes with its outer one (in when it is in). A page that declares part of its boundary below its own level (a `fact` inside a group of it, which would be its copy's or its component's) is made, as before: `--check` says which (`pages · always made …`). A scene that does not read with its pages left out (something outside names what is inside, past section 4's checks) is read with every page made, from then on, and says so once (`pages · … does not read with its closed pages left out`), as `rows::all` does for rows.
- **What a user may see.** A page opens as late as its reading: from the disk cache a fraction of a second for ola's scene, a whole compile the first time (section 13). Its props start at their written values each time it is made again (a scroll inside it starts at its top), as section 3 said a page unloaded would; what has to last goes in a fact, which is the scene's. The copies of components in a page are numbered in the page's own stretch of the copies counter (`page_copies_base`), so a page made or let go does not move the names of the copies read after it: they keep their state, and the page's own take none of theirs (#195).
- **Reading ahead.** When the render has rested 5 s (`PLEAMAR_READ_AHEAD_SECS`: nothing held, dragged or scrolled, and no reading come), each page left out whose reading with it is not on disk yet is compiled so, one at a time, on a thread at the lowest priority (`SCHED_IDLE`, nice 19), and kept on disk, then let go: a later first opening reads it back instead of compiling it. `PLEAMAR_READ_AHEAD=off` turns it off; without a disk cache there is none.
- **Switches.** `PLEAMAR_LET_GO=off` makes every page (and keeps every row), as before; `PLEAMAR_LET_GO=rows` lets go of rows only. `PLEAMAR_ROWS=all` makes every row and page: the scene byte for byte as before (`examples/scene-fingerprint.rs`, whose print of a page leaves out `def`, `leavable` and `out`).

Checked: `scenes::from_file::tests::a_closed_page_is_left_out_and_made_when_asked` (two pages left out, one made because of a fact deeper in; facts, texts and models the same; with both asked for, the scene read as before; let go after its `keep`, asked for again when it holds), and a film, `tests/page_let_go.rs` (opened, closed, opened again, against `PLEAMAR_LET_GO=off`: the same frames but for the few after each opening).

## 13. A row's branch made only where its record shows it (2026-12-10, branch `row-branch`)

**The problem** (measured on ola's design copy, 2026-12-10). The chat's row template holds, for every piece an agent built, a child shown only when the row's record carries that piece (`column pz19 { show: m.piece == 19 … piece19.Piece(…) }`, generated by ola's `thread.py`, `message_block`). Every row made (48 at first, up to 160) got every piece's whole drawing, although a piece shows in one row at most: two pieces with lists of their own cost 34 486 and 32 081 instructions a row, and the scene went from ~1.0 M to 4.4 M instructions (3–4.8 GB of window). `include "slot.plm" while m.piece == 1` inside the row saves nothing (a page is one for every row, section 12: its condition holds in some row, so it is made in all) and cannot take its measured height inside a layout (it is not a child of the stack).

### 13.1 Surface: none new

What the language user writes is what ola already writes: a child of a layout (`column`, `row`) inside a `for`'s row —the row's own child, or deeper in the row's layouts, as ola's pieces are (`column { … column pz19 { show: m.piece == 19 … } … }`)—, with `show:`. It is made only in the rows whose record shows it when all of this holds (`Compiler::row_branch`):

- its `show:` reads **only its row's record** (`m.piece == 19`, `m.kind == 2 and m.open`; constants and `let`s that fold to constants allowed): no property, no fact outside the record, not `index`;
- it does **not hold for a record as written** (every field at its declared value): a chat's bubble (`show: m.piece == 0 and …`) is there for most records and stays made in every row; a piece (`m.piece == 19`) is there for few;
- it **weighs**: an estimate of what it makes (each statement one, a component's body where it is used, a `for`'s body times its model's `max`, at most 48) of at least `PLEAMAR_BRANCH_MIN` (200; ~400 instructions). Below that, a reading again would cost more than the branch holds (ola's one-line `row pline` stays made).

`--check` says it: `rows · N branches made only in the rows whose record shows them …: L of M left out now`, and `PLEAMAR_BRANCH_LOG=1` prints each candidate's weight.

**Why automatic is safe, and where it is not.** Left out, a branch is exactly what its `show:` makes it when it does not hold: no room in its layout (its presence is 0: no length, no gap, no `count`), nothing drawn, its zones inactive. What else it could do while hidden, and what was decided:

- *Something outside names what is inside* (a zone's `.hover`, a named layout's `.height`, a rule `on press allowb` beside it): the scene does not compile with it left out. The mistake names what it did not find; the branches left out that write that name (`names_written`: the words after the first of each of their statements) are made in every row from then on (`branch-site:LINE:COL`, `rows::keep_branch_site`) and the scene is read again, up to 16 times; it says which (`rows · …: the branches written at … are named from outside them: made in every row`). Those places are kept beside the disk cache (`<hash>.branch-sites`), so the next window does not pay the failed readings again. A mistake that names nothing left out: every branch is made (`branch:*`), and it says so with the mistake. No silent difference. On ola, 4 places of 25 are so (a card whose `of_d_appr.height` its row reads, the card with `allowb`, two in other lists).
- *Its measured size*: inside the layout it is the same child, read the same way when made: its height is measured as always (13.4).
- *Its own facts, props and rules*: a branch made later starts at its written values, as a page does (section 3); a fact declared inside a component used in it is that row's own (`xd_drag_i` of `x_drafts`), so nothing outside reads it.
- *Rules that run while hidden* (`on change`, `every`, an event): in the always-made scene they ran once per row, hidden or not (48 times for `x_drafts`' `on change cur`, each a copy of the same write; `emit vid_pause` 48 times). Left out, they run only in the rows that show the piece. This is the one behaviour that changes, and only towards what the author meant; it is the page contract of section 5 ("an event to an unloaded page is not heard") applied to a row.
- *Zones, names, `--say`, the screen reader*: a hidden branch's zones were inactive and not on screen; left out, they are not there. An agent's `press pz19` finds nothing in both.

`include "x.plm" while COND` written inside a row is not changed: it is still a page (one for every row, section 12). Inside a row, write the child with `show:`.

### 13.2 Mechanism: the «wanted» memory, as rows and pages

- **Identity.** A branch is asked for by `branch:MODEL:K:LINE:COL` (`rows::branch_key`): its list, its copy `K`, and where it is written (line with its file's number, column). The copy is the record's: with `key`, a record keeps its copy while it is there (the logic places records in copies, `__there`/`__place`), so a branch asked for follows its record when rows shift (messages added, older history prepended). Without `key`, copy `K` is index `K`: a prepended record moves every record to the next copy, their branches are asked again there and let go where they were.
- **Left out.** A reading from a file (the same `rows::reading` as rows and pages) skips the child in every copy not asked for (`rows::branch_left_out`), and notes every branch of every row made, made or not, with its condition (its `show:` times its row's presence) in `Scene::rows.branches`. A row that holds a branch is read, not stamped (`stamp::refuse`: what it notes, and which of its branches are in, differ from row to row); on ola that costs less than the branches saved (pass 2: 7.7 s with every piece in every row, 3.0 s now).
- **Asked for.** Each round the render evaluates those conditions (`let_go_and_grow`, `true_now`). Every branch left out whose condition holds, and not asked for yet, goes into **one** reading again, with whatever else that round asks (rows, pages). A burst —history loading 48 rows each with a piece— is one reading; what arrives while a reading is on its way is asked for, all of it, in the next one (`GROWING`: one reading at a time). Asked keys of rows no longer made (rows let go, records gone) are forgotten when branches are asked or let go.
- **Let go.** A branch made whose condition has not held for `PLEAMAR_LET_GO_BRANCH_SECS` (30 s) and that has been there a second, while nothing is held or dragged, is let go by the same road.
- **Disk cache.** What is asked for is in the cache key (`rows::asked`, every `branch:` key), with the switch and `PLEAMAR_BRANCH_MIN`; the cache `FORMAT` is 4 (`Rows::branches`).
- **The switch.** `PLEAMAR_BRANCHES=off` makes every branch in every row (the scene as before, byte for byte: `a_rows_branch_is_made_only_in_the_rows_asked_for` compares it). `PLEAMAR_LET_GO=off` turns it off too; `PLEAMAR_LET_GO=rows` (ola's setting) keeps it on: it is the rows' feature, independent of pages.

### 13.3 The frames in between

A record that shows a branch not made draws its row **without it** until the reading comes (from the disk cache, a fraction of a second; the first time a combination of branches is read, a compile). Chosen over reserving its size: the size of a piece that lays itself out (`column pz24 { piece24.Piece(room) }`) is only known by making it, and a fixed size from the generated `group { size: … }` would leave an empty box exactly where the piece will be, which is as visible as its absence. In ola a piece's record draws nothing else (its bubble's `show:` is `m.piece == 0 and …`), so the row is empty for those frames: the piece arrives like a message does. When it comes, it takes its room; a list stuck to its end (`stick: end`) glides back to its end as when a row grows there, and `keep: visible` keeps what is seen in place when it comes above.

Filmed (`tests/row_branch.rs`, 20 fps, the virtual clock of `--film`): 40 keyed records, three with a list of 60 inside; one hides it and another shows it at 1 s; at 2.5 s ten records more, one showing it. Against `PLEAMAR_BRANCHES=off`: the frames that differ are the first three (the branches asked for at start), and after each record shows one, ~15 frames (the reading, ~150–400 ms in a debug build, then the stick's glide); from one second after each, every frame is the same, but for a spring's last 2/255 on thin lines while nothing else moves. Hiding one changes nothing: the always-made one hides at once too, and it is let go 0.5 s later with no frame changed.

### 13.4 Its height

A branch made is the same child of the same layout, read the same way: its length, gap and presence go into the stack's `Places`, `·placed`/`·along` sums and `count` as when it was always made; the compiler's layout sums named with the copies counter are re-settled by name when the scene comes (`settle_made_now`, as for rows grown). Checked by the film (the rows under a branch are where they are in the always-made film) and by the unit test (every branch asked for: the same compiled scene).

### 13.5 `--check`

`--check` reads the scene as the window does (branches and pages left out) and, when anything was left out, **once more with every page made and each row's branch made once** (in the first row that reads it: `branch:once`), and reports that reading's errors. So a mistake inside a piece or a closed page is said by `--check` again (the problem of section 12, where a closed page's mistake was not said).

### 13.6 Measured on ola's design copy (`deskpieces/base`)

`pleamar --check ola.plm` of the owner's design copy (release build, this 3-core machine, loaded, `nice 19`, `PLEAMAR_LET_GO=rows` as ola runs; a fresh disk cache unless said):

| | before (`PLEAMAR_BRANCHES=off`, the same binary) | branches made where shown |
| --- | --- | --- |
| instructions | 4 425 048 | **568 718** |
| properties | 715 114 | **99 433** |
| rules · zones | 28 071 · 25 021 | 14 261 · 11 793 |
| reading it, pass 2 | 7.7 s | 3.0 s (the first window ever: four failed readings more, 13 s, once) |
| `--check`'s peak resident memory | 2.1 GB | 0.71 GB |
| its disk cache file | 308 MB | 45.5 MB, read back in 370 ms |

21 places are made only where shown (each piece, each kind of card past the weight, the dock's rows' heavy parts), 4 always (13.1). `--check`'s second reading (every page and each branch once): 115 289 properties, 654 854 instructions — under the 1 226 492 measured with the list pieces drawn once, because the cards are left out too.

**From «the record shows it» to «drawn».** The reading again with it: from the disk cache when that combination of branches was read before (a window started again on the same chat): ~0.4 s plus what the render takes in. A combination read for the first time (a new piece message) is a compile: ~3–3.5 s of pass 2 here, loaded and at `nice 19` (a quiet machine, less). The test scene's film, a debug build: 150–400 ms. That compile is the cost this road keeps, and what 13.7 would remove.

### 13.7 Towards parts

What this adds is what the prototype route of `design-scene-parts.md` needs, without the language changing: a branch has a stable identity (`branch:MODEL:K:SITE`), its condition is compiled apart from its body and kept in the scene, and what is made is chosen per copy. Replacing the reading again by compiling each branch once as a relocatable unit (stamp's `Unit`/`Reloc`) and putting it in a row at run time needs what step 3–4 of that design need (the walking order spliced, parts at the tail of the lists, a slot per row whose length the stack reads). Until then a branch costs a reading of the scene: 1–2 s from the disk cache on ola, against an estimated few ms carried.

## 14. Rows as instances of one row compiled once (prototype, 2026-12-10, branch `row-instances`)

**State: built and on by default** (2026-12-12, `PLEAMAR_LAZY_ROWS=0` turns it off: then no slot is made and the scene is byte for byte the one before; §14.7 says what is built). The step after §13: not a branch of a row, the **whole row** of a `for` is compiled once as a relocatable prototype (§13's `LazyProto`, `stamp`'s relocation) and each row of the list keeps only a slot; an instance is attached to a slot while its row is near what the list shows, detached when it is far. A list of 160 records no longer makes 48 (or 160) unrolled copies of its row: it makes 160 slots and the ~25 instances the view and a screen around it need.

### 14.1 What a row's slot keeps while detached

- **Its size**: the slot's two properties (`·lbw`/`·lbh`) are what the list's layout reads for the row's length, as for a branch (§13.4). Detached, they keep **what the row last measured** (a branch's go to 0: a hidden branch takes no room; a far row does). So the list's extent, `count`, the places of the rows after it, the scroll's range and `stick: end` are what they are with every row made.
- **Its key**: the slot is copy `K` of its `for`; with `key`, a record keeps its copy (`__there`/`__place`), so a slot follows its record when records are added or moved, and its place along the list is the copy's `·placed` (`Behavior::Places`), as when unrolled.
- **Its record's facts as they were when it measured** (`SlotState::record`): when one changes while it is detached, the row is measured again.
- Nothing else: no instruction but its two edges, no zone, no rule, no behaviour.

**Measured without being drawn.** A row never attached (or whose record changed while detached) is stamped into a block of its prototype, its own `Bind`s, `follow`s and places settled, its size read into the slot, and the block given back at once (`measure_row_slot`: no draw, no zone, nothing else learns of it). At a scene's first round every present row is measured so, and the lists placed, before what is near is asked (or every row would be near at 0).

### 14.2 When a row is attached and detached

`when` = the row's presence (its `count`, as §13) × **near**: the row's span `[at, at + length]` overlaps `[s − seen, s + 2·seen]`, where `s` is the list's scroll kept within its range and `seen` what the list shows along (one screen of margin before, two after). It is an expression of the scene (properties of the list and the slot), evaluated each round with the branches' (`sync_lazy_branches`); the frame that attaches a row settles its size binds at once, so its first frame is complete. A row far for `PLEAMAR_LAZY_ROWS_SECS` (60 s) while nothing is held or dragged is detached, and before that the one that has been far the longest when all that is made weighs more than `PLEAMAR_LAZY_ROWS_KEPT` (240,000 instructions, properties and behaviors): scrolling back over a chat then finds its rows made, and a very long one does not grow without end. One that moves by itself (`LazyRuntime::moves`) is kept 5 s: more would have the window going round for what nobody sees. No more than 2 ms of it are done in a round; its block goes to its prototype's free list (every instance of a prototype has the same sizes: no compaction) and the next row attached reuses it.

**Only a row directly in a list that scrolls itself** (`column … { view: …; for … }`) is a candidate: `near` needs the list's own scroll and view. A list inside another that scrolls, a list in a row of another list, a row with its own `show:` and a row inside an `include … while` page are read as before (14.6).

### 14.3 Inside a row

What a branch prototype carries (§13, `compile_lazy_proto`): its zones (with hover/press springs, gestures), rules written in the row (`on press hit …`, relocated to the instance's zones), inner lists that scroll (their wheel/drag/stick rules), texts, measures (`Instr::Text` measure properties are the instance's own), springs, `z:` blocks inside it, and the record's facts and texts relocated per instance (`row_facts`/`row_texts`/`row_props`: the slot's own table of `(id in the prototype's row, id in this row)`). A rule outside naming something inside a row refuses the prototype (the row is read as before), as for branches.

### 14.4 Records moving, hot reload, the disk cache

- Records added at the top of a keyed list: their copies are new slots (measured the round they are present), the other rows keep their copies and move with their `·placed` springs, exactly as unrolled.
- A reload (hot or a reading again) is a new scene: the runtime is reset (`LazyRuntime::reset`) and the first round measures again. A scene let go is let go as read (`lazy::back_to_base`).
- The disk cache key has `PLEAMAR_LAZY_ROWS` (`scene_cache::ENV`); `Scene::lazy` (prototypes and slots, with the two new `serde(default)` fields `row`, `present`) is in the cache file.

### 14.5 Measured (debug build, this machine)

| scene | every row made | rows as instances (base) | one instance |
| --- | --- | --- | --- |
| `tests/row_instances.plm` (a zone, a box, a text), `PLEAMAR_ROWS=all` | 2 407 instructions, 1 807 properties, 401 zones | 2 407 instructions, 1 806 properties, 1 zone (400 slots) | 2 instructions, 2 properties, 1 zone |
| a heavier row (a box, 2 texts, 10 chips with a zone each), 400 records, `PLEAMAR_ROWS=all` | 11 207 instructions, 9 807 properties, 4 401 zones | 2 407 instructions, 1 806 properties, 1 zone | 24 instructions, 22 properties, 11 zones |

The heavier row, filmed in a release build (`--film`, 4.5 s, the wheel down 80 notches, `PLEAMAR_ROWS=all`): **90 frames identical** on and off; the process's peak resident memory **317 → 212 MB**; 37 attaches (median 0.22 ms), 19 detaches, 400 rows measured at the first round (median 0.12 ms each, ~0.5 s in all on this loaded machine: load average 12 on 3 cores, a few outliers of 0.4–0.9 s are the machine).

A slot costs 6 instructions and 4.5 properties (its edges, the stack's child wrapper, `·placed`, its size pair): rows lighter than that gain nothing; ola's chat row (thousands of instructions) gains almost all. Attaching a row: 0.2–0.5 ms in a debug build (stamp, relocation, readers/onlookers in O(row)); measuring one detached: 0.15–0.4 ms. The film (`tests/row_instances.rs`): 130 frames identical with the switch on and off while the wheel goes down 60 notches and back up 70, 5 records are added at the top and one record grows while its row is detached (93 attaches, 70 detaches, 31 blocks reused).

### 14.5b On ola's designs (`--check ola.plm`, release, `PLEAMAR_LET_GO=rows`, live values)

| design | off | on (chat row as an instance, carrying its branches) | on (as committed: a row whose inner branches weigh ≥ 4000 is not an instance) |
| --- | --- | --- | --- |
| factory (`pre81c`) | 329 667 instructions, 100 260 properties; `--check` 4.2 s, peak 353 MB | **122 777, 34 053; 2.2 s, 179 MB** (the chat's row: a prototype of 4 426 instructions; 76 rows of 4 lists) | the same (its row's inner branches are light) |
| owner's (`deskpieces/base`) | 637 900, 113 470; 13.4 s, 491 MB | 522 972, 82 050; 6.2 s, 428 MB — but the chat row's prototype is **81 145 instructions** (every piece in it): each row attached would cost that | 630 684, 113 181 (85 small rows of 7 lists; the chat is read as before) |

(The counts are the scene as read: an instance attached adds its prototype's size. The factory's chat at 25 rows attached: ~122 777 + 25 × 4 426 ≈ 233 k against 329 667.)

**Why ola's chat (`model said`, `thread.py`'s `thread.plm`) was not an instance when this was written, by how much it blocked** (it is one now, §14.7):

1. **Its pieces are branches inside the row** (`column pz19 { show: m.piece == 19 … }`, 32–34 k instructions each, 13 branches weighing 76 k together): a branch inside a row being compiled as a prototype is made with it, so every instance would carry all of them. Needs **nested slots**: a branch slot inside a row prototype, relocated with each instance and attached inside it (the walking orders spliced recursively, slots made and dropped with their row). Until then such a row is refused (`PLEAMAR_LAZY_ROWS_INNER`).
2. **Its bubbles' heights are their texts, measured as drawn**: a row never attached measures by its binds alone (14.1), so the rows above what was seen would be short until seen (and the frames differ there). Needs the text engine to measure a row's texts without drawing them.
3. **Its rules emitted an event declared further down** (`src_menu`, in `chat/memmenus.plm`, included in a group drawn later): fixed in the prototype by declaring events written in plain groups before the drawing pass (`declare_events_early`). The lasting fix is to compile a prototype's rules with the scene's rules.
4. **The 48-row cut** still reads the scene again to grow the chat (48 → 96 → 160 rows, 1–3 s each): with rows as instances every record should have its slot from the start, for those lists only.
5. The other big lists: 64 sites in lists that do not scroll themselves (a list inside a column that scrolls, lists inside rows), 106 rows with their own `show:`, and rows inside `include … while` pages (settings, models, approvals, diffs) are read as before.

### 14.6 Not covered by the prototype

- **A height that comes from a text measured as it is drawn** (a bubble whose height is its wrapped text): a row never attached is measured by its binds alone, and its text's measure is 0 until it is drawn. Kept rows keep their real height; never-seen ones would be short until seen (the frames differ there). Needs the text engine to measure a row's texts without drawing (the shaping is there; the measure properties are written by the render).
- **Branches inside a row instance** (nested slots, 14.5b 1).
- **Rules compiled with the prototype**: they are compiled when the row is (§13's way), so a rule naming a fact or zone declared further down the scene fails and the row is read as before (events: declared early, 14.5b 3).
- Lists that do not scroll themselves (a list inside a scrolling column, nested lists), rows with their own `show:`, rows inside an `include … while` page, `windowed` lists (a window the layout works out), grids (`wrap`), separators (`between`), a row with a `z:` around it.
- `PLEAMAR_ROWS`' cut (48 rows, more by reading again) still applies: rows as instances should make every record's slot from the start, but only for the lists whose rows are instances (decided after the row compiled; the switch turning the cut off for every list tripled the factory scene).
- Detaching while the wheel turns (detach waits for quiet, so a long scroll holds what it passed until it stops); `--say`/the screen reader see only attached rows.

### 14.7 Coming in after the scroll, and heights measured over the rounds (2026-12-13, `chat-rows`)

**A row comes in once its list is where this frame shows it.** The round's first look (`sync_lazy_branches`, before the rules) only lets go of what went far, and stamps the rows an order or a screen reader names. After the wheel, the springs, `stick:` and `keep:`, a second look measures the rows now near the view, stamps them with their pieces, settles them (`settle_lists`: their binds, then the lists' places where a height changed, the lists at rest at their end, the ones that keep what is seen), and looks again if that moved something, eight times at most. Then their texts are shaped (`shape_texts_of_new_rows`) and the drawing's order (`arrangement`) is worked out again, since they were not in it. So a jump or a thumb dragged many views at once is whole in its first frame. What is near but not in sight comes in ahead, 2 ms a round (`ROWS_AHEAD`); what is in sight, whatever it takes.

**Heights** (`row_size::measure`). A row not stamped is measured by evaluating its prototype with its record's inputs, its texts asked of the workshop; its key (what its size reads) says when it must be measured again. Exact before the paint: what is near, and, for a list never placed, as many rows as fill its first screen and one more from where it starts. In a list that holds what is seen where it is (`keep:`, or `stick:` at its end) the rest are placed with a guess, the mean of those measured, and measured 3 ms a round, nearest first: opening a conversation does not wait for all of it. In a list without either, the content would move under the eyes: all its rows are measured at once. A film measures everything at once, or over the rounds with `PLEAMAR_LAZY_ROWS_SLOWLY`.

**A far row's piece** is not stamped to learn its height: it counts as tall as it was the last time this row was near (`SlotState::site_sizes`), or as the last one of its kind (`LazyRuntime::last_sizes`), or as its own `size:` says, or 160 pixels. Passing over pieces never seen, the list's length is corrected as they come in; what is seen does not move.

**A rule that sends a stuck list elsewhere unpins it** (`list.scroll: 0`), as the wheel does: the list's end moves as heights are corrected, and following it took the list back on its way.

Checked (`tests/row_instances.rs`, every frame against every row made): the wheel at 400 and 700 pixels a notch, a jump to the end, the thumb down and up; a chat with jumps, measured at once and over the rounds; pieces from the second pass on. Three moments of the chat film differ because they are right a frame earlier here: the opening, a record added at the end and older ones put in at the top.

### 14.8 What a row holds, and what it carries (2026-12-12, `chat-rows-b`)

On by default for the lists that qualify. A `for`'s row directly in a list that scrolls itself becomes an instance; a row that cannot be one is read as before and `--check` says why (`rows   · read as before: <model> at <place>: <why>`). With the value mount and nested sites, ola's chat qualifies: `pleamar --check ola.plm` on a design made by `engine/tests/test_units_mount.py`'s way says `said: 160 slots, rows as instances (4 309 instructions each)` and the scene is `ok` (33 678 properties, 123 567 instructions). The other lists say their line (`its list does not scroll itself (no view:)`, `the row has its own show:`, `inside a page`).

**A row is held while a hand or the person is using it**: a zone hovered, pressed or dragged, the text being selected (copying is whole, also with the pointer dragged past the edge), the field being written in (or parked while the keyboard is away), a live picture (video), and an animation that has not reached its end yet (a transition still on its way must not point at a block another row may take). A piece with its own logic is not held for that reason: far away it is let go whole.

**Everything else travels with the row.** When it is let go (`LazyRuntime::keep_state`, in `src/lazy.rs`), the facts a rule changed and the properties left away from where they started are kept by their place in the prototype (a detached row's block may be taken by another row, so names would not do), and the same for each site attached inside it, by its place among them and its prototype. `restore_state`/`restore_child_state` give them back before the instance's binds settle, so the first frame after it comes back is right. A step opened, a tab chosen, a spin's rest and a field's text (a model text, in the host) are the same when the row comes back.

**A far piece is not drawn, does not animate and asks for no frames.** Its instructions, zones, springs, rules and layers are detached with its row; its own facts and texts are the host's and stay (its logic may go on writing them), and what its rules and springs had is kept and given back. A site inside a row is never stamped on its own (`parent_attached` in `sync_lazy_branches`). When a record's piece changes while its row is far, the new candidate is attached when the row comes near, its events reaching the right record (`on pieceK.tell#mN`, relocated per instance), also after records were added above.

Checked: `tests/row_holds.rs`, filmed on and off, every frame identical — `tests/row_holds.plm` (a selection, the field typed into while its row is far, a step opened, a tab of the row's own, a spin's rest) and `tests/row_holds_pieces.plm` (a piece per record; events after a switch while far and after a record above; a fact, a logic's answer, a spring and a spin's rest kept; the far piece let go and not stamped again). The pieces' own tests: `tests/row_instances.rs`.

Not covered yet:
- **A row never attached measures without its piece** (its height is its piece's, measured as it draws): the first frame of a list stuck to its end can differ there until builder A's first measurement of rows lands. Rows that were attached keep their last height; a change in a far piece's height shows when it comes near.
- **`--say` and the screen reader** see attached rows only. Their words by name (`--say text said.3.body`) still answer, since a model's texts are the scene's; a zone, field or label of a detached row is not in the tree and cannot be pressed or read. Smallest fix: while a reader listens (or a `--say` asks for a zone), attach every row of the lists with instances — they are clipped, not drawn, and the price is paid only then.

### 14.9 What is not shown is not made (2026-12-14, `r2-parts`)

A row or a unit compiled whole carries every card, menu and panel it might show: a chat message of ola is 4 461 instructions of which some 50 are seen. So the compiled prototype is **cut where it hides** (`src/lazy_cut.rs`); the language, the compiler and what is kept on the disk know nothing of it.

**Where it is cut.** A group drawn under an opacity that is exactly nothing while a condition does not hold (`show:`, `group { show }`, a presence on its spring: it counts as there until the spring has come to rest at nothing) and that has ten instructions or more. Groups inside groups are cut in their turn: a tree. A group stays with what holds it when it has a mount, particles, a window or a terminal inside (its inner groups are looked at), when a zone of it would be alive while it hides, or when a rule of a zone outside names one inside.

**What goes and what stays.** A part has its instructions, zones, `z:` blocks, the rules of its zones, and the `Bind`s only it needs. What acts by itself stays in the row and goes on while the group hides, as always: a spring's `follow`, a keyed list's places, a spin, `on change`, `every`. A `Bind` whose property is read outside *only multiplied by the group's presence* (a card's height in its column's sum) goes with the part and writes the row's property: while the part is away that property is stale, and multiplied by nothing.

**Nothing is written again.** A part names things by their number in the whole prototype; `LazyProto::own` says which are its own, and the rest are in its slot's `row_props`/`row_facts`, given by the instance it was cut from. The group's two instructions stay in the row and the part's are drawn between them; its `Bind`s and rules run in the whole's order among the row's (`LazyRuntime::splice`). The order of drawing, the layout and the names are the whole's.

**Coming in.** Each attached instance keeps the conditions of its parts, and a part gets a slot only while its condition holds, so the looks over the slots are not dearer. The conditions are asked (`ask_parts`, only when something they read was written) at the start of the round, after the rules, and after the springs: a part is there, settled, in the same frame it starts to show, and one that comes with its row comes in the same pass. It is let go as a branch is, `PLEAMAR_LET_GO_BRANCH_SECS` after it stops, and not while a hand is on it. Its state goes to what holds it (`Kept`, now a tree). What a `Bind` works out again is no longer kept.

**Memory.** A row gone keeps only what cannot be worked out again, and the blocks of its parts are used again by others (not given back to the system). The name of a property with its row's mark no longer carries the number of its block, so a name is made once per row and not once per block it ever had.

**Heights.** `LazyProto::whole` is the prototype as compiled (`LazyBranches::whole`): a row not stamped is measured with it, as before.

**The checker.** `PLEAMAR_LAZY_PARTS=0` stamps everything whole; `tests/row_parts.rs` films both and wants the same frames.
