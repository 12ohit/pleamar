# Design: units — a piece compiled alone, mounted where it is seen

**State: F0 (this document and `src/units/mod.rs`), 2026-12-11.** Branch `units`, from 6b61b3d.

## 1. Why

Today a design is one program. `include` and `import` unfold every file into one scene, compiled
in three passes over the whole tree; a page included later may read anything loose before it
(section 10 of `design-deferred-include.md`). So:

- changing one piece compiles and checks the whole design (ola: 5–26 s, once 12 minutes and 1.7 GB);
- a piece checked once is checked again when anything else changes;
- each theme of ola is a full copy of the design, compiled whole;
- a new engine build invalidates every cached scene, so the first start after an update recompiles all;
- every row of a list repeats what it may show; the row-branch prototypes (`crate::lazy`) only
  soften it, and they are born inside a whole-design compile.

A **unit** is a file compiled on its own, kept compiled by its own content, and mounted into a
running scene only where and while it is seen. Hot reload stays: changing a unit recompiles that
unit and re-mounts its live instances.

## 2. What a unit is (language)

A unit is a `library` file whose exported component is mounted, not unfolded:

```plm
library {
    text title = "…"                 // interface: filled from outside (by name, per instance)
    fact count = 0                   // interface: a fact the host or the logic sets
    model items                      // interface: a model
    event tell                       // interface: an event it emits (host or logic hears it)

    component Piece(room: number = 620) {
        size: room, col.height
        …                            // anything: rules, springs, zones, components of its own file
    }
}
```

**What a unit sees** (and nothing else):

1. its own file: its declarations, components, lets, colours, springs;
2. the files it `import`s itself (libraries; unfolded into the unit as today);
3. its **parameters** (`Piece(room: …)`): per instance;
4. its **interface declarations** (`text`, `fact`, `model`, `event` at the top of the library): per instance, by name;
5. the **global facts** every scene has (`input.*`, `time`, `ticks`, `screen.*`, `theme.*`, `lang`…):
   the list is `units::GLOBAL_FACTS` plus any name starting with `theme.`.

Anything else the unit names is a compile error, said where it is read:

```
pieces/x/x.plm:12:9: 'sidebar_w' is not something this unit can see: a unit sees its own file,
what it imports, its parameters, its interface (text/fact/model/event) and the global facts.
Pass it as a parameter (`Piece(sidebar_w: …)`) or declare it (`fact sidebar_w`).
```

**What the host sees of a unit**: nothing by name. Its size (`size:` of the component, measured
per instance like a row branch's `size_w`/`size_h`), its events, and what it writes to its
interface facts/texts. No property, zone or let of a unit is readable from the host.

## 3. Mounting (host side)

```plm
mount "pieces/x/x.plm" Piece(room: w - 32) while open_x
```

- `mount PATH COMPONENT(ARGS) [while EXPR]`, anywhere a drawing statement may go, including
  inside a `for` row (one instance per row where `while` holds).
- `ARGS` are expressions of the host, evaluated in the host; each becomes a hidden host property
  bound to it, mapped into the unit's parameter (`param.NAME`) for that instance.
- Interface names map by name into the host: `text title` of the unit is the host text
  `PATH-ID.title` per instance, where `PATH-ID` is given with `as`: `mount "…" Piece() as p7` →
  `p7.title`, `p7.count`, events `p7.tell`. Without `as`, the interface lives in a fresh name per
  site the host cannot address (events still bubble to the logic as `PATH:event`).
- Not mounted while `while` is false (default true): nothing of it exists; mounted in ~1 ms when it
  turns true (the unit is already compiled); kept `crate::lazy::LazyRuntime::grace()` after it turns
  false, then let go (same as row branches).

## 4. Compiled form and runtime (reuse of `crate::lazy`)

A compiled unit is a `UnitProto` (`src/units/mod.rs`): a `crate::lazy::LazyProto` with **no row**
(its `row_*` fields are the neutral values `UnitProto::neutral_row()` gives) plus its `UnitIface`.

- Everything it reads from outside is in the proto's `ext_facts` / `ext_texts` / `ext_props` /
  `ext_images` (and `UnitProto::ext_signals`) **by name**: global facts by their name, interface
  names as `iface.NAME`, parameters as `param.NAME`: a number in `ext_props`; a colour as four
  properties `param.NAME.r`/`.g`/`.b`/`.a` (it keeps its alpha); a text in `ext_texts`; an image in
  `ext_images`. A `spring` parameter needs a default and is fixed when the unit is compiled. A
  parameter's default is a constant (a number, yes/no, a colour, a text, an image of the library or
  a path, `+ - * / ( )` over numbers and the parameters before it), in `Param`.
- **Closed** (track E): a unit's proto names nothing of the compile it was made in by number
  (`crate::lazy::leaks`, checked by `compile_unit`). Its own properties and facts are `0..`
  (`src_props`/`src_facts` 0) — the component's, then each library `prop`/`pose` and each imported
  library's `fact` (**every instance has its own**, with its spring) — and the outside ones after,
  in `ext_*`. Its texts `0..own_texts.len()` are its own (an imported library's texts), its images
  `0..own_images.len()` too (every image the library and its imports declare, by path; a site
  that gives an image by its name is drawn instead), its shaders `0..shaders.len()`; its signals
  are numbered by `ext_signals` (`on`, `emit` and particles' `burst`). `add_instance` adds the own
  texts, images, shaders and fonts to a scene once per unit (`LazyBranches::unit_own`) and maps them
  per instance like the rest (`LazySlot::row_texts`/`row_images`/`row_signals`). Gradients and
  paths are inline (no id); fonts are named (`UnitProto::fonts` is added to the scene's).
- An interface text or fact a site does not give is the host's `SITE.NAME` if it has one, else
  made so (starting as declared, `UnitIface::text_values`/`fact_values`); an event `iface.NAME`
  is the host's signal `SITE.NAME`, made when missing. The host's names are found through
  `LazyBranches::names`, made once per scene and grown with it.
- Not yet: a library's `gesture` and `layer` (the scene's own: one pose, one player of gestures) —
  a clear error; so `tests/plugins/face.plm` is not a unit yet.
- Mounting = adding the proto to `scene.lazy.protos` (once per distinct unit key in a scene) and a
  `LazySlot` per site (per row for a site inside a `for`), whose `row_facts`/`row_texts`/`row_props`/
  `row_images` map each ext id to the instance's host id (global facts → the host's fact of that
  name; `iface.*` → that instance's host names; `param.*` → the hidden host props of its args).
- The run time attach/detach is today's `sync_lazy_branches` + `stamp_instance` +
  `LazyRuntime::alloc_block`/`write_into_scene`/`clear_in_scene`, generalized so a slot need not
  come from a row.

## 5. Cache (on disk, by content)

`UnitKey` = hash of: `FORMAT`, the engine's `scene_cache::build_id()`, the unit file's bytes, the
bytes of every file it imports (transitively), the component name, and the shared names it mentions
with their declarations (track C, section 6). **Nothing of the host** goes
in the key: the same unit mounted by two hosts, two themes or two rows is one cache entry.

Stored under the scene cache folder (`XDG_CACHE_HOME`/`PLEAMAR_SCENE_CACHE`) in `units/`, one file
per key, written with `scene_disk::to_bytes`. A missing or unreadable entry is compiled again.
Size limit: shares `PLEAMAR_SCENE_CACHE_MB`; oldest entries go first.

`pleamar --check pieces/x/x.plm` on a file that is a library with one exported component checks it
**as a unit** (compiles it alone, prints its interface and counts, `: ok ·` line as today) and writes
its cache entry. Target: about a second for an ola piece.

## 6. Phase F1: three tracks in parallel

Shared: this document and `src/units/mod.rs` (types and signatures). A track changes the shared
types only by adding fields/functions; it says so in its report. Each track works in its own
worktree/branch from `units` and merges back into `units` (done by the integrator).

| Track | Owns | Delivers | Tested by |
|---|---|---|---|
| **A · compile** | `src/language/unit_compile.rs` (new), the compiler's entry for it, `units::compile_unit` | a `UnitProto` from a file alone; the visibility errors of section 2; `--check` of a unit (section 5, without the cache) | `tests/units_compile.rs`: sample units in `tests/units/`; error cases; counts |
| **B · mount at run time** | `src/lazy.rs`, `sync_lazy_branches` in `src/render.rs` | slots not born from rows: `LazySlot` with an instance context instead of a row; many instances of one proto in one scene; param props mapped per instance; attach/detach as today | `tests/units_runtime.rs`: builds slots over protos compiled today (e.g. the row-branch proto of `tests/branch_stamp.plm`) and checks frames equal to the always-made scene |
| **C · cache** | `src/units/cache.rs` (new), `units::load` | store/load by `UnitKey`, invalidation by content/build/imports, size limit; `load` calls `compile_unit` on a miss | `tests/units_cache.rs`: keys change only with what should change; round trip; a corrupt file is recompiled |

**After F1 (integrator):** the `mount` statement in the compiler (section 3) wiring A + B + C, and a
film: a piece unfolded with `include`/`import` against the same piece mounted as a unit, frames identical.

**After F1, done (track D, 2026-12-11):** `src/language/mount_statement.rs`. The units a scene mounts
are loaded (`units::load`) before it is compiled, never in the middle (a unit is compiled by the same
compiler). At the site the compiler emits a row branch's slot (`emit_lazy_slot`: size properties, splice
point, what is around it) with a placeholder proto; once the rules are compiled, `finish_mounts` makes
it the unit's instance in place (`add_instance`). Arguments: hidden host properties bound to their
expressions (three for a colour), or a text (words in quotes, or a host text named). The interface
declarations of the unit's library are declared again in the host under the instance's name (`as NAME`,
else `mountK`), per row inside a `for`; its events are mapped per instance (`LazySlot::row_signals`), and
its own names carried to the instance's (`units::instance_marks`: `#unit__0` → `#@NAME[@ROW]`). A
mount's `while` is its `show:` for the layout around it. A unit's error is said in the unit, then
`mounted at HOST:line:col`. The unit's files are the host's too (watched, in the scene cache's check).
Not yet: images in a unit's interface; defaults of text/colour parameters
(they must be given). (Reading `NAME.x` above the mount: done in track G.)
Films: `tests/units_mount.rs`, `tests/units_runtime.rs`.

**Track G, done (2026-12-11): what a host shares, and one interface per name.**

- A **shared file** lists names and types, no values: `shared { colour card, ink · number bw, bh ·
  bool dark · text who }` (`src/language/shared_file.rs`, `units::read_shared` → `units::Shared`).
- The host says `share "chat/shared.plm"` at its level (`Compiler::share`, `mount_statement.rs`, read
  in pass 2 when its `let`s are known). Each name must be the host's, of a fitting type, else an error at
  that line. Each becomes hidden host values bound to the host's own (`bound_arg`, as a mount's
  arguments): a colour four properties (r, g, b and its alpha), a number one; a bool is the host's fact
  itself (or the fact a `let` names), a text the host's text. They are given to every instance whose
  unit reads any (`Site::shared_props`/`shared_facts`/`shared_texts`, in `finish_mounts`).
- The unit is compiled with the declarations: the host written for it (`unit_compile`) declares each
  shared name by its bare name (a colour as a `let` over four properties `unit__s__NAME__r…`, a number
  a `prop`, a bool a `fact`, a text a `text`), so the unit reads them typed; its proto names them
  `shared.NAME` (`shared.NAME.r`/`.g`/`.b`/`.a`) in `ext_*`, and `add_instance` maps them to the site's.
  A name the unit declares itself, or a parameter of that name, is its own. `UnitIface::shared` lists
  the names it was compiled with.
- Key: the shared file's bytes are added to the unit's files (`cache::key_for_shared`; the only change
  to `cache.rs` with `UnitCache::load_shared`). Never the host's values: one entry per unit and shared
  file. `units::load_shared` / `compile_unit_shared` take the host's `Shared`; without one, the unit's
  own `share "…"` (inside its `library`, relative to it) is used, for checking it alone. `pleamar --check
  piece.plm --share shared.plm` checks with a given one (it wins over the unit's own, as the host's
  does). Imported as a library, a unit's `share` is dropped (the scene's names are read as ever).
- The shared file is one of the scene's files (watched, in the scene cache's check:
  `mounted_files`).
- **One interface per `as NAME`**: before the body is read (pass 0, `declare_mount_interfaces`), the
  interface of every mount named with `as` is declared once at the scene's level; every mount with that
  name —in several places, and in every row of a `for`— is an instance with that one interface (its own
  zones and springs still). So `NAME.count` is readable above the mount. Two units under one name is an
  error. A mount without `as` keeps its own interface per site (per row).
- Errors (the survey's repros, `tests/units/host-colour*.plm`, `own-colour-unseen.plm`): a colour the
  unit cannot see says so and suggests a `color` parameter or `share` (never names the hidden host
  file); a unit's own colour read where a number goes says it is a colour, not that it is unseen.

Films: `tests/units_mount.rs` (`shared_names_are_drawn_as_inline`, `one_name_is_one_interface`);
compile: `tests/units_compile.rs`.

**Track C (theme architecture, 2026-12-15): what a host shares beyond values, and its key.**

What a host needs to share with its regions (a sidebar, a composer, a thread) is more than colours and
sizes: its lists, its events, its pictures, and values the region sets. A shared file now says them too:

```plm
shared {
    colour card · number bw · bool dark · text who, draft
    image avatar                                  // the host's image: a file, an icon, or live (`= from path`)
    fact open                                     // a fact the unit sets: the host's own
    prop slide ~calm                              // a property the unit moves, with that spring
    event go, picked(k)                           // the host's event: the unit emits it and hears it
    model items max 8 { name: text; v: number }   // the host's model: the unit lists it in a `for`
}
```

- **Reading** (`shared_file::read`): `image`, `fact`, `prop`, `event` take names as the other types; a
  `prop` line may end with its spring (`~calm`, `~300ms`, `~spring(300, 20)`), an `event` name may carry
  its values (`picked(k)`; a trailing `->` is allowed and means nothing here); a `model` is one per line
  with its block, as a scene writes it. What the unit needs beyond the kind is in `Shared::decls`
  (`prop slide = 0 ~calm`, `event picked(k)`, the model's text): the unit's in-memory host declares them
  as written (`unit_compile`); an image is declared there as a placeholder icon, as an image parameter is.
- **In the unit's proto**: everything under `shared.`: `shared.pic` in `ext_images`, `shared.open` and a
  model's `shared.items.3.v`, `shared.items.count` in `ext_facts`, `shared.items.3.name` in `ext_texts`
  (an image field in `ext_images`), `shared.slide` in `ext_props`, `shared.go` in `UnitProto::ext_signals`.
- **Host** (`build_shared`, at the `share` line): each name must be the host's, as the file says: an
  `image`; its own `fact` and `prop` (given as they are, never a bound copy: what the unit writes is the
  host's); an `event` with the same values; a `model` with the same `max` and fields. Else an error at
  the `share` line that says what differs. A model is given as every record's field and its counts under
  the shared name. `SharedHost` gains `images` and `signals`; `Site` gains `shared_images` and
  `shared_signals`; `LazyBranches::deferred_shared` carries `images` and `signals` too.
- **Per instance**: `shared_for` (and `prepare_deferred` for a deferred mount) gives a site only what its
  unit reads (`units::mount::shared_read`, `only_read`): a shared model is many names and a row has an
  instance each. The lists are sorted by name and looked up by halves (`mount::shared_id`).
- **Live**: nothing is copied. The unit's ids map to the host's own, so the logic filling the model, a
  live image's new picture, a fact set by the host or by any unit are seen at once, without compiling.
- **Key**: by the shared names a unit **mentions**, not the shared file's bytes. `cache::shared_read_by`
  scans the unit's files (and the inner units it mounts) for words, conservatively (code, texts' `{…}`,
  comments: a word too many costs only a separate entry, never a wrong one), and `Shared::only` keeps
  those names and their declarations, sorted by name (the file's order is not part of it); that is what is keyed (`key_for_shared`) **and** what the unit is
  compiled with (`load_shared`), so the compiled unit is a function of its key. A name added to the
  shared file, or one changed that the unit never writes, leaves its key; a name it writes changed
  (another kind, another spring, another model) changes it. A unit cannot read a shared name without
  writing it, so nothing it is compiled with is missing. `UnitIface::shared` now lists only those names.

Films and checks: `tests/units_shared_more.rs` (`units_shared_wide.plm` against
`units_shared_wide_inline.plm`, the key, the host's errors); `tests/units_compile.rs`
(`the_key_changes_with_the_shared_file`).

**Track C: `input` and `focus` on a text in a unit.** It was not the unit: in any copy —a component's,
a `for`'s row, and so the row a unit is compiled in— an `input NAME` declares its zone under the text's
name with the copy's mark (`lcq#F1`), and that alias shadowed the text for whatever came after it in the
copy: `on submit lcq`, `lcq = "…"` failed (`there is no text called 'lcq#F1'`), and `focus lcq` quietly
became a terminal's focus. Now `input_field` keeps the text's name in the copy (the alias is put back as
it was), and `zone` finds a field's zone by the copy's mark when the name is a text (`on enter lcq`,
`on drop lcq`). So a unit types in its own interface text (each instance's, also per row), in a shared
text (the host's), and in a library text, with `focus`, `on submit` and the text written in its rules.
Film: `typing_in_a_unit_per_row` (`units_input.plm`); check: `units_input_rows.plm`.

Later phases (not now): (F2 hot reload of one unit and its Luau logic are built: sections 7 and 7.1);
F3 ola mounts its pieces and faces and checks only the changed unit; F4 themes as `theme.*` values;
F5 rows of a list as unit instances, only those in sight.

## 7. F2: hot reload of one unit (track H, 2026-12-11)

`src/units/reload.rs`. The scene's watcher (`scenes::from_file::units_now`) knows the units the scene on
screen mounts and the files its host read itself (`LazyBranches::unit_sources`, `host_files`, noted with
the plugins). When every file that changed is a unit's (its `.plm` or what it imports) and none is the
host's, the scene is not read again:

1. `reload::plan`: each unit touched is loaded again (`units::load`: compiled, or found by its key) and
   compared with the one the scene runs with (`UnitCache::by_key`: kept in memory, `gone`, or on disk).
   It has to fit what the host compiled for it (`reload::fits`): the same component, parameters,
   interface (`text`/`fact`/`model`/`event`) and their starting values, the same texts, images, shaders
   and fonts of its own. Else the whole scene is read again (`reload · …: only units changed, but …`).
   A unit that does not compile: the one running stays, and its error is shown as a scene's.
   A file it carries that is not a `.plm` (an image, a shader, a font) changed: read again whole (the
   pictures are made again with it); the unit is compiled again because its key has those bytes.
2. `ToRender::Units`: the render swaps it (`reload::swap_in`): the new proto is added (the old one stays,
   holding the blocks let go of it), each instance's maps are made by name from what it mapped (every
   name the new unit reads has to be one it mapped, or a global the host has: else the whole scene is
   read again), its slot points at the new proto, and its block is noted in `LazyRuntime::swap_now`.
   `sync_lazy_branches` detaches those whatever their grace and attaches them again from the new proto
   in the same frame; a block of the same size goes to the new proto's free list (used again at once).
   The render answers through a channel; the watcher waits for it (5 s at most).
3. State: an instance's own properties (`x`, `v`, `target`) and facts start from what they had, by name,
   where the new one has the name (`LazyRuntime::carry`). The interface is the host's and stays.

Cache key (track E's report): a unit is kept under the key of its `.plm` files (`key_for`); its
`UnitProto::key` is that with the hash of each file it carries (`assets`: its compile's attachments,
its images from files, its fonts), and one kept whose assets say something else now is compiled
again. A file's hash is read again only when its date or size changed (`cache::asset_hash`). The
files a unit carries are watched with the scene. `cache::FORMAT` 2.

Log lines: `reload · PATH: only units changed: FILE (N instances) swapped in X ms (loaded in Y ms), the
scene not read again`, then `reload · the new scene on screen: … ms after its files changed`.

Measured (2026-12-11, release, headless film, a host of 1500 rows mounting one unit): from saving the
unit to its new frame on screen 66–67 ms (the unit loaded in 0.6–1.1 ms, swapped in 0.02 ms, attached
again in 0.02 ms; the rest is the watcher's polling and settling, 120 + 60 ms at most); the same host
read again whole (a host file or the unit's interface changed): 111–117 ms (read in 42–49 ms). The gap
grows with the host: the swap does not depend on it.


### 7.1 A unit's logic: one per `as NAME` (track K, built)

A library `pieces/beatpad/beatpad.plm` with a `beatpad.luau` beside it is a **plugin** when a scene imports it
(its Luau state and thread of its own, the names its library declares under its name, its own
permissions and approval). Mounted, the same logic runs the same way. Since `as NAME` makes one interface
in the host for every instance of that name (also across the rows of a `for`), there is **one logic per
`as NAME`**, not per instance:

- **It is a `Plugin` of the host's scene**: `finish_mounts` adds to `Scene::plugins` a `Plugin { name: NAME,
  logic: the unit's .luau (UnitIface::logic), permissions: UnitIface::permissions, mounted: true }` the
  first time it meets that `NAME`. From there everything is the plugin's, headless, film and window alike:
  the thread, `Frontier` (what the scene writes under `NAME.` reaches it, what it writes goes to the
  scene), the `logic · plugin 'NAME' · permissions …` line, `--approve`, the watcher of the `.luau`
  (`PLUGIN_LOGIC`) and `--check`'s reading of the logic (`logic_luau::check_logic`).
- **Names**: a plugin sees its names bare and the logic thread puts its prefix on them (`qualified`). With
  the prefix `NAME`, `text.title`, `fact.count`, `model.items`, `on("tell", …)` and `emit("tell")` mean
  `NAME.title`, `NAME.count`, `NAME.items`, `NAME.tell`: the interface the host declared for the mount.
  Imported, the prefix is the library's name (`Pad.title`). The piece's code does not change.
- **Without `as`**: the hidden name of the site (`mount0`, …): one logic per site, the same rules.
- **Events from a row**: an event is each row's own in a `for` (`NAME.tell#r0`, `#r1`, …). The logic of
  `NAME` hears `tell` for each of them (`logic_luau::LuauScript::unmarked`), with the row's mark as a second
  argument (`on("tell", function(payload, row) … end)`, `row` is `"r0"`; nil outside a row). `emit` takes
  the row the handler received: `emit("tell", payload, row)` reaches `NAME.tell#<row>` (that instance
  alone). An `emit("tell")` **without** a row reaches `NAME.tell`, which exists when the mount is not in a
  row; from a row-mounted unit the event is each row's, so it is an error that says to give the row (the
  handler's second argument). Built (track Q).
- **Permissions and approval**: `UnitIface::permissions` is the `permissions { … }` of the unit's library
  (read from the plugin its compile makes). The approval is the library's plugin's (`permissions::key` is
  the canonical path of the `.luau`, the fingerprint is its code and what it asks for), so one already
  approved by `pleamar --approve` for a scene that imports the library stays approved when mounted, and the
  other way. Unapproved, it runs touching nothing and says so.
- **Two of the same file**: an imported library and a mounted one (or two `as` names of one unit) are two
  plugins (names `Pad` and `M`, each its own state): both run, separately. Two mounts with the same `as
  NAME` are one.
- **Lifetime**: its interface exists when the scene loads. Since F5, the plugin starts at the
  first attachment under its mount name (§10). It stays running as instances come and go and
  when only the unit's `.plm` is hot-swapped
  (`reload::swap_in` does not touch plugins). A change of the unit's logic or permissions is not a swap
  (`reload::fits` refuses it: the whole scene is read again). It starts again when its `.luau` (or a module
  it `require`s) is saved, as a plugin does, and when its interface changed (the names under `NAME.`
  that a new scene has differ from the ones it started with: `LuauScript::interface`): the scene is
  read again whole then and `plugin 'NAME' · its interface changed: … starts again` is said. One that is
  no longer mounted goes (`plugin 'NAME' is gone`).
- **Cache**: `UnitIface::permissions` is new in the compiled unit: `cache::FORMAT` 3.
- **`--check`**: of a scene with mounts, the logic is read as a plugin's (a name it writes that the unit
  does not declare is a warning with its line: `there is no text 'titel' in the boundary of plugin 'M'`);
  of the unit alone, `unit · Piece: its logic is …/pad.luau (run once for each name it is mounted as)`.
- **The logic of a library the unit imports** (built, track Q): a library with a `.luau` beside it that
  the unit imports is a plugin of the host too, named `NAME__LIB` (`NAME` the mount's name, `LIB` the
  library's), started once per mount name, with the library's `text`/`fact`/`event` declared in the host as
  `NAME__LIB.x` and the same approval as when the library is imported (by the canonical `.luau` path).
  Its boundary is that plugin's, not the unit's instances: two instances of the unit do not share it (a
  later step).
- **The row's mark**: it is the `for` copy's (`#r0`, `#r1`…: the variable's name and the copy's place),
  also with `key`; a keyed row keeps its record in a copy but the mark still follows the place, not the
  record's key. Design for it: the mark of a keyed row should be the record's key (what the logic gets as
  `row` and what `emit(…, row)` names), read by the render from the row's key field when it dispatches.

Tests: `tests/units_logic.rs` (frames equal to the imported plugin's, once started, restarts, approval).

### 7.2 A unit mounting another (built, track Q, 2026-12-12; sites of its own, track D, 2026-12-15)

```plm
library Thread {
    model rows max 40 { kind: number; on: number }
    component List(width: number = 300) {
        mount "top.plm" Card(width: width / 2) as Top          // Top.label readable here
        for r in rows {
            mount r.kind of {
                1: "ask.plm" Card(width: width - 20) as Ask
                2: "plan.plm" Card(width: width - 40) as Plan
            } while r.on > 0
        }
    }
}
```

- Inside a unit's compile a `mount` is a **site of the unit's own**: what a mount is in a host (a slot with its
  size properties, splice point, what is around it, its `while` and value), emitted inside the outer prototype as
  a site of a row made an instance is (§14 of `design-deferred-include.md`). The inner unit is loaded first (its
  own key, through the same cache), compiled alone. Its arguments are hidden properties of the outer prototype
  bound to their expressions (they read the outer's parameters, its own names and its row's record); `while`
  reads facts (the outer's, its interface, its row's record); in the outer's `for` there is one site per row;
  `mount EXPR of { … }` picks per site. Each must be named (`as NAME`): its interface is declared once in the
  outer one as `NAME.x` (also across rows), part of the outer's interface (`UnitIface::texts`… under
  `NAME.x`), so a host that mounts the outer as `P` sees `P.NAME.x`.
- **Compiled form**: `UnitProto::nested` (the sites, in the outer's own numbers: an inner unit's name is the
  outer's own id or one of its `ext_*`; an inner unit's own text or image is `units::INNER_OWN | k << 16 | i`)
  and `UnitProto::inner` (the inner units, each whole). `lazy::renumbered_site` renumbers a site as
  `renumbered` does the proto.
- **In a host**: when the outer proto is added (`units::mount::nested_sites`: as read, swapped in, loaded late),
  each inner unit is added once (proto, own texts, images, fonts, shaders) and the sites are the outer proto's
  `LazyBranches::nested`. When an outer instance is attached, `LazyRuntime::make_sites` makes its sites
  (`ProtoReloc::unit_site`: the maps composed through the instance's, its `when` times the instance's), and
  each attaches its inner unit only while its own condition holds: one instance per row and only the card
  the value picks. An inner instance's name is under the outer's (`P.Ask`, `P@3.Ask` for an outer in a host
  row), so two never share a zone's or a property's name. Detached with the outer (and the outer kept while
  one of its sites is attached).
- **Not yet**: three levels (a unit mounted inside a unit that mounts another is refused, as is a cycle: `a
  unit cannot mount itself: a.plm → b.plm → a.plm`); an inner unit's own logic is not run (only its drawing and
  interface); a text argument or a value's selector in words in quotes inside a unit (they make a text, which a
  prototype cannot carry: give a text the unit has); an outer unit with sites is not cut (`lazy::cut`).
- **Cache and hot reload**: the inner's `.plm` files are part of the outer's key (`cache::with_mounts`) and are
  watched with it (`iface.imports`). A change in an inner file recompiles the outer unit and swaps the outer's
  instances (`reload::swap_in` puts the new sites in place; the instances are let go with what is inside them and
  attached again); the whole scene is not read again (`reload · …: only units changed: outer.plm (N instances)
  swapped…`). A change in the inner's interface fails `reload::fits` and reads the scene again whole.
  `cache::FORMAT` 6.
- Films: `tests/units_nested.rs` (`nested_is_drawn_as_unfolded`, `a_change_in_the_inner_unit_swaps_the_outer_alone`,
  `nested_in_rows_with_parameters_while_and_a_value`, `a_change_in_a_unit_of_the_rows_swaps_the_outer_alone`);
  the imported-library logic: `an_imported_librarys_logic_runs_when_the_unit_is_mounted`.

### 7.3 A region of a window as a unit (track D, 2026-12-15)

A window's own bar, a side panel or a status strip can each be a unit: what such a region needs works inside
one as written inline. A `z:` group is part of the prototype (`LazyProto::zblocks`, its `z` read as any
expression of the unit), a zone keeps `handle: self` (`ZoneRare::handle`, copied with the zone: a press and a
move carry the window, two presses never do), and `on key …` in the unit is a rule of the prototype, heard by
the whole scene by each instance attached. A film says `film   · the window is carried
(edges N)` where a compositor would take the window. Film: `tests/units_regions.rs`.

### 7.4 A unit speaks the scene's language; an include inside a unit (track J, 2026-12-15)

```plm
// lang/es.plm, imported by the scene only
library LangEs { translations es { "Skip" = "Omitir" } }

// units/cards/ask.plm: no `import "../../lang/…"`, no `fact locale` of its own
library Ask {
    component Card() {
        size: 200, 30
        text "Skip" { at: 0, 0; size: 12; color: #fff }      // «Omitir» while the scene's locale is es
        box { from: 0, 0; size: 4, 30; color: #f80; show: locale == es }
        include "parts/stripe.plm"                             // a part, put in place as in a scene
    }
}
```

- **Translations**: a unit is compiled with the scene's `translations` (its own blocks and its libraries'),
  only the pairs whose original its files write (as written, or with `\"`/`\\`), every language in the
  scene's order. `locale` is a global name for a unit (`units::is_global`): it is the scene's `locale` fact,
  so the scene or the logic switching it switches every instance at once. A unit that imports translations
  itself still can: its pairs go over the scene's, a language the scene lacks after the scene's. In a scene
  with no translations, a unit with its own gets a scene `locale` made at its first language (`en`; a unit
  loaded late, F5, cannot make it and says so). `locale == es` names a language, so a unit that writes it is
  compiled against the scene's tables; checked alone (`pleamar --check unit.plm`) it needs tables of its own
  (an `import` of the language files), else `es` is unknown there.
- **Key**: the pairs it is compiled with and the languages' order are part of it (`units::translations_text`);
  a unit that writes none of the scene's texts and never names `locale` is compiled and keyed as alone.
  The tables reach every way a unit is loaded: the scene's compile (`mount_statement::preload`, from the
  `translations` blocks of its body: `translations_in`), a unit loaded late (`deferred::Loader`, from
  `Scene::translations`), hot reload (`reload::Mounted::translations`) and an inner unit (the outer one's
  scene's): `units::with_host_translations`.
- **`include` in a library** (a unit's or an imported one): a part, put in place in the component as in a scene
  (`Reader::resolve_imports` resolves the library's includes; the part's imports are the library's). Its file is
  one of the unit's files, in its key and watched. Before, it reached the compiler as a page mark and panicked.

- **A mount's `while` reads its arguments**: a word of the `while` the host does not have that is an argument's
  name is that argument's expression, in parentheses (`mount_while_expr`; only when the `while` does not read as
  written, so a host name keeps its meaning).
- **A text's live size, still, is exact**: a `size:` from a property or a fact was laid out at whole quarter pixels
  (so a size that glides does not make a layout each frame); now only while a property it reads moves. At rest (a
  token, a size shared with a unit) it is laid out at its value, as the same number written (`gpu::at_rest`).
- **A keyed list in a unit**: `for r in rs key r.id` over the unit's own model was refused («it changes what was
  made before it»: the model was declared, unkeyed, before the `for` was read). The unit's keyed `for`s are read
  from its source first (`mount_statement::keyed_fors`) and its model is declared keyed (`UnitHost::model_keys`),
  as is the interface the host declares (`interface_decls`). A model may also say it: `model rs max 4 key id { … }`.
- **A box named in a `repeat` inside a unit** (`row mcb.$j { … }` with `on press mcb.0`): a named stack was the copy's
  (`mcb.0#…`), but its alias lived in the `repeat` turn's scope, gone by the time the rule was read, so the rule
  found «no named shape or zone». The alias now also goes in the copy's scope (`declare_here`), for zones and
  named `row`/`column`s alike; in a scene's component too. In a `for` row the stack stays the scene's, as before.

## 8. Includes as units (track N, 2026-12-12)

An `include "chat/launcher.plm"` of the scene's body (or of a `group` of it) is a **transparent unit**: the part's
drawing and rules are compiled alone (as a unit), kept by content, and mounted where the `include` stood; the
names it declares and the names it reads are the host's, with no `as` prefix. **Off by default**:
`PLEAMAR_INCLUDE_UNITS=1` turns it on, `0` off (see 8.3 for why). Code: `src/language/include_units.rs` (the
rewrite), `mount_statement.rs` (the transparent mount), `reload.rs` (the swap). Tests: `tests/units_include.rs`
(+ `units_include.plm`, `units_include_group.plm`, `units_include/`), `tests/units_include_reload.rs`.

### 8.1 How

1. The reader (`resolve_includes`) splices the part as ever, and marks it (`include·unit` … `include·end`) when
   the include is a direct child of the main file's `scene` or of a `group` that is (`Reader::scene_level`), has
   no `import`s before its `part` and no `include` of its own. Includes `while …` (pages) keep their page marks
   around the unit's marks.
2. `include_units::apply` (after the includes are resolved, before the imports) rewrites each marked region, with
   the table of what the scene declares (`prop`/`pose`, `fact`, `text NAME =`, `model`, `event`, `image NAME =`,
   `let` — a `let` is a colour when it is written as one; groups included, components and rows not):
   - **Stays in the host**, as it is today: the part's `prop`, `pose`, `fact`, `text NAME = …`, `model`, `event`,
     `image NAME = …` and `let`. They are the host's names: the host, the other includes and the logic read
     and write them as ever; the host reads them in its first two passes, which are cheap.
   - **Goes to the unit** everything its drawing pass reads: groups, boxes, text, `on`/`every` rules, zones,
     `follow`, … (`compiler::pass_of_entry` is 2). Written as a library in memory:
     `library IncUnit { <models/events/images it declares or reads> component Piece() { <the part's lets, then its
     statements> } }`, registered under a hidden path beside the include (`.NAME.include-unit.plm`, never on disk:
     `include_units::virtual_source`, read by `Reader::open`/`resolve_imports`/`compile_unit_alone`).
   - **What it reads of the host**: every word the unit's statements mention (also inside `{…}` of a text) that the
     host declares is shared with it (`units::Shared`: its names and types, whose text is part of the unit's key,
     never the host's values): a `prop` and a `fact` and a `text` are the host's own (direct, so the unit writes
     them: `on press: slide: 1`), a `let` is a hidden property bound to it (a colour: four), a model or an event
     is declared again in the library (its interface, mapped by bare name to the host's: `iface_host` with an
     empty instance name). A part's own `let`s are copied into the component, not shared. A `prop` the host gave
     a spring (`~calm`) is declared with it in the unit's in-memory host, so `slide: 1` in a unit goes with the
     same spring (`Spec::host_springs`; without it the unit's rule ran with the default one: one frame ahead).
   - A `mount "<hidden path>" Piece() as inc·K` replaces the statements (K counts the includes of the scene); the
     compiler mounts it as any unit (`Pending::include_shared` is the table's `SharedHost`).
3. **Fallback**, in three layers; the first two say it on stderr, one line each:
   - *Per include*, before: `note · include FILE inlined: WHY` for a part that cannot be a unit (a loose property,
     a component call, `component`/`surface`/`layer`/… at its top, an `import`, a host image it reads, no drawing
     at all; a name it declares inside its groups that the host or another include reads, or that one of its own
     host-staying `let`s reads; a name the scene declares more than once that it reads).
   - *Per include*, after: if the scene with units does not compile and some errors fall on a unit's mount (the
     unit does not compile alone, cannot be mounted, reads something the host has not), those includes are denied
     and the scene is read again with the rest still units (up to 6 tries; `PLEAMAR_INCLUDE_LOG=1` says what
     each try found).
   - *Whole*: errors left in the host (it reads a name only inline shows) → the scene is read again with **every
     include inline** (`note · FILE: read again with its includes inline: …`), so every mistake is told as it
     always was. A unit's own in-memory host is compiled by a nested reading; only the outermost counts and retries
     (`include_units::Reading`).
4. **Cache**: the unit's key is its library's bytes + the shared table (names and kinds) + the engine's build, as any
   unit. The table is only what the part mentions, so a change elsewhere in the host does not recompile it.
5. **Hot reload** (point 2): the include's file is the unit's, not the host's (`host_files` leaves it out). When it
   changes, `reload::plan` writes the library again from the file (`include_units::rebuild`) against the names it
   was written with and swaps the one unit (`reload · FILE: only units changed: … swapped in`; film in
   `units_include_reload.rs`: the last frame equals a fresh start). If what the part declares for the host (the
   statements that stay in it) changed, or it reads a host name it did not before, or it cannot be a unit any
   more: the scene is read again whole, as before.

### 8.2 Limits (what is left)

- Includes at the scene's level or in a `group` of it; one inside a `for` row, a component or another kind of
  node stays inline (a row's would need the row's names bound).
- A part that includes another (`picker` → `stickerpick`, `thread` → `appline`, `built` → `builtstate`) stays inline.
- A part that calls a component of the *host*'s carries its source into the library (8.4). A component of its own file
  would need that file in the key; not yet.
- A part that draws a *live* host image (`image pic = from path`) still stays inline (8.4: `bview`); an explicit
  `share` of an `image` (track C, section 6) carries one. A host text used as an `input` (`input name`, `focus name`)
  no longer fails (track C); whether `launcher`, `memory` and `agentpage` now become units on the real scene is not
  measured.
- A part that includes pages, or is a page of its own with `while`, works against a page's names (8.3: the marks and
  the mount no longer make the host's file the page's).
- A change in what the part declares for the host (a new `fact`, a `let`) reads the whole scene again. Next step:
  those few statements are the host's first passes and could be re-read alone.
- Rows made (stretch 3): a list that grows past its rows inside an include still reads the whole scene again; the
  include's unit would recompile with more rows if its models' rows were part of its key and the host's names
  stayed unchanged. Not started.

### 8.3 On ola's real scene (a private copy of the design; release build; `--check ola.plm`, `PLEAMAR_LIVE_VALUES=1 PLEAMAR_LET_GO=rows`)

The design's 16 scene-level `include`s of `ola.plm` sit inside one `group` (plus the ones inside the parts, which stay
inline). With groups, the first reading makes **14 units, 2 inline** (`bview` reads a live host image, `steps` reads from
the host what it declares inside). Then the units that do not compile alone or cannot be mounted are sent back inline
one try, and the rest stay units: `screens` (mounts a unit), `memory` and `agentpage` (read names of their own rows),
`newversion` (shares a name the host only has through another include's `let`), `prmenu` (no size to mount in a layout)
and `launcher` (see 8.4). **8 includes are units and 8 stay inline; the scene is not read again inline.**

The 8 host errors of the previous state are gone. Their cause was `find_pages`: an include made a unit writes its marks
(`include·unit`/`include·end`) and its `mount` at the host's line, and `find_pages` took that line's *file* (`ola.plm`)
as belonging to the page. So every name declared in `ola.plm` (`bw`, `cv_x`, `chat_y`…, all `let`s above the page, and
the component `WsIcon`) became a page's, and reading it from `thread.plm`'s `share` or from `launcher.plm` failed.
`find_pages` now skips the marks and the transparent mounts (they are the include's file, not the host's). The log
(`PLEAMAR_INCLUDE_LOG`) now says the error's file name, not its number.

| run (cache) | inline (`=0`) | units (`=1`) |
|---|---|---|
| cold | 4.4 s, 557 MB peak | 11.5 s, 594 MB peak |
| warm | 0.57 s, 358 MB peak | 0.56 s, 420 MB peak |

The cold cost is the first reading (compiling the 14 units, 6 of which are then denied) plus the one retry's host
compile (8 units are already in the process' cache); there is no third reading and no inline fallback. The printed
counts differ by construction once includes are units: their bodies are prototypes, not the scene's instructions
(`ola.plm: ok · 104373 properties, 339351 instructions, 15684 rules, 14109 zones` with 35 prototypes against
`110116 / 360851 / 16739 / 15127` with 27 inline), so `--check` cannot say the same numbers as inline; the equivalence
is the film (the include-unit films compare frames) and the units' own `--check`.

### 8.4 Host components and figures in an include (done)

A part that calls a component of the host's (`launcher` calls `WsIcon`) no longer stays inline: `scan_host` keeps the
host's `component`s and its `figure`/`image` declarations (a figure's `file "…"` path made whole), and `build` copies
the called component's source into the library — recursively, and with the figures it draws and the names it reads
(shared like the part's own). The source is part of the library's text and so of the unit's key; the figures' files are
`assets` (keyed and watched). An image of a *live* text (`image pic = from path`, a stream of the host's) is still not
carried: a shared text is declared after the import that reads it. `bview` stays inline for this.

`launcher` stayed inline for another reason, found here: `lcq` is a host *text* that the part uses as an `input`
(`input lcq`, `focus lcq`). Inside the unit's synthetic host the component is drawn in a `for`, so the input's text was
read with an instance mark (`lcq#unit__0#Piece1`) that the unit's scene does not have, and the nested compile failed.
`memory`/`agentpage` failed the same way (`mcb.0`, `ap_name#unit__0#Piece1`). Fixed by track C (section 6): the mark
was the input's zone's alias shadowing the text in any copy, not something of units.

### 8.5 Hot reload on the real scene

Not measured: in a headless `--film` of the copy (`--seconds 90`, 1 fps, a `corner:` bumped in `ola.plm` and in
`frame.plm` at 45 s and 60 s) the watcher reported no change at all, although the same procedure on
`tests/units_include.plm` swaps the unit (`reload · … only units changed: … (1 instance) swapped in 0.05 ms
(loaded in 3.3 ms), the scene not read again`, the scene on screen 46 ms after it was put in place). So the swap path
works; why the real copy's watcher does not fire is open (its file list or a settle loop; `tests/units_include_reload`
covers the path on a small scene). The default stays **off** until the cold read is closer to inline and `launcher`,
`memory` and `agentpage` can be units.

## 9. A mount chosen by a value (units-v, 2026-12-12)

A row of ola carried one `mount` site per piece (`mount "pieces/x.plm" Piece(…) while m.piece == 21 as piece21`),
so its template grew with the number of pieces: about 21 sites per row, each with its own placeholder slot, its
own argument properties and its own declaration of the piece's interface. The unit machinery itself is per unit;
what grew was the row.

```plm
mount m.piece of {
    21: "../pieces/beat/beat.plm" Piece(room: w - 32) as piece21
    22: "../pieces/fixed/fixed.plm" Piece() as piece22
} while m.piece > 0
```

- **The candidates** are declared with a number (`21:`) or words in quotes (`"beat":`), then the unit's file,
  optionally its component and arguments, and always its name (`as piece21`). The component, arguments and
  `while` after the block are the defaults for candidates that do not give their own; a candidate that gives a
  component uses its own arguments (empty when none are written). All candidates of one site are read in the
  same `while`, row and page as a plain mount.
- **One slot, one interface per candidate name.** Every `as NAME` is declared once at the scene's level, as a
  named mount is (`declare_mount_interfaces`), including its events: `piece21.title`, `piece21.count`,
  `on piece21.tell` are readable and usable anywhere, and the logic of the piece is the plugin `piece21`, as with
  a separate mount. Nothing of ola's logic changes. An event a row's instance emits reaches the one
  `piece21.tell` (a handler inside the row works; the value mount has no per-row event name, which is what
  ola's row handlers already turn into one `piece21_tell`).
- **The value picks per instance.** The selector (a number expression, or a text: words in quotes or one of the
  host's texts) is read where the slot is, over the host's facts and properties as `while` is. The candidate whose
  key equals it is shown; no match, or `while` false, and nothing is mounted. Changing the value detaches the
  shown candidate and attaches the new one through the same `LazyRuntime` block/free-list path a row branch uses
  (the slot's block is tracked by the proto it was stamped from, `SlotState::proto`, so a block always returns to
  its own proto's free list).
- **Before F5**, candidates were `units::load`ed (from the cache by their own
  bytes) before the scene compiles, as separate mounts always were; a candidate nobody shows has a proto in the
  scene but no instance, no blocks, no per-instance properties or facts. The slot is a single `LazySlot` with
  `selector`/`text_selector` and `choices: Vec<SlotChoice>`; each `SlotChoice` keeps that candidate's proto and
  its `row_*` name maps, so `stamp_instance` sees the picked candidate as a slot.
- **Size**: the one slot measures the mounted unit's size with its own `size_w`/`size_h` bindings, as a plain
  mount does.
- **Hot reload (§7)**: each candidate is its own `UnitSource`; a change in one candidate's file swaps only that
  unit (`reload::swap_in` points that choice at the new proto and leaves the other choices alone), and an
  instance showing another candidate is untouched. A candidate that does not compile keeps its running version
  and says so, as a unit always did; the other candidates keep working.
- **Errors**: a bad candidate file is the unit's own error (it starts with the file), said at that candidate's
  line, then `mounted at HOST:line:col`; the other candidates still compile and mount when the error is only in
  the one candidate's file (the compiler reports it; a run with the scene cache keeps the old scene as any unit
  error does).

### 9.1 Measured (2026-12-12, release, headless, a synthetic scene)

200 keyed rows, 21 candidate pieces (each a unit of one box and one text), one row showing exactly one piece:

| | separate mounts (`mount … while r.piece == K`, 21 sites per row) | one value mount |
|---|---|---|
| `--check` (3 cold runs, no cache) | 0.05 s / 0.05 s / 0.05 s | 0.03 s / 0.03 s / 0.03 s |
| compiled scene, `--check` line | 6049 properties, 6051 instructions | 1223 properties, 291 instructions |
| slots in the scene | 4200 (21 × 200) | 200 |
| peak RSS, a 3 s headless film (`VmHWM`) | 368 MB | 276 MB |

The check time is the units' own compilation (the same 21 units in both, and these are tiny); the gain is what a
row holds: its 21 placeholder slots, argument properties and name maps are gone. A real ola piece is much bigger
than the synthetic box, so the row and scene-size gain scales with the piece, and the RSS gain with the slots.
Candidates are loaded (compiled, or from the units cache) before the scene is compiled, as separate mounts always
were: what is deferred today is the per-instance work (no block, no argument properties, no instance maps for a
candidate no row shows), not the unit's first compile. Compiling a candidate at its first selection (a runtime
request to the loader) is implemented in §10.


## 10. F5: load a unit when first selected

The host reads the library's declarations, the component signature and its defaults, the logic
path and permissions, and the dependencies to watch. It declares the interface and binds mount
arguments during its normal passes. An interface cache entry (`.iface` under `units/`) holds
this parsed data and the inputs that produced it. It has its own format version, independent of
the executable's build ID, so a new build can read the interfaces it already has. Unit prototypes
still have the executable in their key. A cached host scene stores deferred sources and bindings.

A slot whose condition holds asks the loader for the selected source. One request per source is
in flight. The loader reads the prototype cache or compiles on a worker and sends a render
message when the result is ready. Until then the slot has zero measured size and no drawing.
The renderer maps the chosen instance's names on arrival, stamps it through the same lazy
block path as a row branch, and binds its size before laying out the host. A list pinned at its
end follows that measurement on the frame it arrives. Value mounts without per-row arguments
share the candidate table across rows.

A mount's plugin starts on its first attachment under that name, with the current values of its
interface. The host can set its facts, texts and models and register its event handlers before
selection. A compiler error from the loader is printed once with the source position, and the
selected slot shows the diagnostic. Other slots remain usable. A body-only edit to a deferred
unit refreshes its source without compiling it. A loaded unit uses the existing hot swap path.
An interface edit invalidates the host. Nested units still compile as part of their outer unit
on first use. Transparent include units retain their existing compile and fallback path.

`--check host.plm` validates every mounted body and its logic. `--check --host-only host.plm`
checks the host with the interfaces in scope. `--grammar` lists the flag under `check_options`.
Detached blocks still go back to their free lists after the grace period. Loaded prototypes
remain resident for reuse.

## 11. What a unit costs (track I, 2026-12-15)

In a self-building app an agent can make a unit that looks right and is too dear to draw: a clock whose
spring never rests, a list of a thousand boxes, a shader on every row. The engine says what each unit
costs, by its name (`as NAME`; a value mount's candidates each by theirs; a mount without `as` by its
site's), all its instances together. Code: `src/cost.rs`.

**To hold** — what one instance puts in the scene: instructions, properties (and how many have a
spring), behaviors (binds, follows; and how many move by themselves every round they are seen: `blink`,
`wave`, a spin, a gaze), rules, zones, facts, and roughly the bytes of those entries (a floor: what an
expression points to is not counted). `pleamar --check host.plm` prints a line for each unit the host
mounts, with its sites (one per mount, one per row for a mount inside a list's rows):

```
cost   · piece21 (pieces/beat/beat.plm): 212 instructions, 40 properties (3 with a spring), 18 behaviors (1 moving by itself), 3 rules, 5 zones, 0 facts · ~61 KB each · 160 sites in rows
```

and `pleamar --check pieces/beat/beat.plm` (a unit alone) the same for its component. A unit mounted
`deferred` (F5) under `--check --host-only` says `not compiled yet`.

**To run** — measured only while someone asks, over the scene's socket (the same one as `describe`,
`probe`; `pleamar --say SCENE …`):

| said | answer |
|---|---|
| `cost` | not measuring: starts, and says so; measuring: what each unit cost since it started (it goes on) |
| `cost 3s` | starts again, measures three seconds (the socket's thread waits), says it and stops |
| `cost stop` | says it and stops (`not measuring` if it was not) |
| `… json` | the same as one JSON object, for a program |

Nobody asking for a minute (`cost::IDLE_STOP`), it stops by itself. While it measures, the render notes:

- **rules and behaviors**: whose each one it works out is known by its index (the instance's block, worked
  out again when an instance comes or goes); the time is taken where a stretch of one unit's work starts
  and ends (so a run of one unit's binds is one clock reading, not one per bind) — in the binds before
  the rules, the rules, the behaviors, and the binds after the springs;
- **springs**: the step's time, shared by how many of each unit's springs may move;
- **drawing**: the instructions of each unit the drawing put together (not those copied from the frame
  before), and the time of putting it together shared by them; painting on the card is not attributed;
- **wakeups**: in each round, which unit's motion, where something sees it, kept the window going round (a
  spring not at rest, a blink, a wave, a spin): `awake_per_s` is how many rounds a second it alone would
  have asked for. A clock that only changes once a second is an appointment, not a wakeup.

Per unit: `instances` now and `most`, `on_s` (seconds some instance was attached), `ms_frame` (its work per
round of the window, averaged over all rounds), `ms_working` (per round it did something in), `ms_max` (the
dearest round), `ms_second`, the parts per round (`ms_logic`, `ms_springs`, `ms_drawing`), `awake_per_s`,
`worked_per_s`, counts (`rules`, `behaviors`, `spring_steps`, `drawn`) and `holds` (as `--check` says it).
For the window: `seconds`, `rounds`, `frames` (rounds that put a drawing together), `ms_round`.

```
$ pleamar --say ola cost 3s
cost · 3.0 s measured · 180 rounds (60.0 a second), 180 drew a frame · a round 2.41 ms
piece21 (pieces/beat/beat.plm) · 1 instance now (1 at most), on 3.0 s · 0.412 ms a round (rules and behaviors 0.120, springs 0.002, drawing 0.290), 0.412 in the rounds it works, 0.700 at most · kept the window going 60.0 rounds a second · each holds …
```

**Overhead.** Off (`None`), each place costs one test of an `Option`. On, a clock reading where the owner
of the work changes, a count per rule/behavior/instruction worked on, and the owners worked out again when
an instance comes or goes (one `u16` per rule, behavior, property and instruction of the scene). Measured
on ola's window with `release-tools/chatrows-rig`: see the track's report.

A host app tells the agent who made a unit when it is over its budget (ola: `engine/agent/unitcost.py`
for the budgets and the words, `watch_unit_costs` in `hub.py` for when it asks). Not yet: a unit's Luau logic's own time (it runs on the logic's thread: `LuauScript` could
time each plugin's handlers the same way), and a `cost` query from the scene's own logic.
