# Live documents — JavaScript in an `html` image

`image NAME = html from TEXT` draws a document, once, with no scripts (see the reference, §«A document»). Add **`live`** and the same image is a *page that runs*: its `<script>`s execute, its buttons answer, its timers tick, and what it paints is drawn in the scene like any other picture.

```plm
text page = "<body><button id='b'>0</button><script>…</script></body>"
image app = html from page live            -- scripts run
image app = html from page live transparent -- … over nothing, not white paper
image app = html from page live system      -- … with a bigger memory budget (64 MB)
```

Without `live` nothing changes: no scripts, nothing from the network. Words after the text may come in any order; `system` needs `live`. A build without the `html-js` feature says once that scripts are not in it and draws the document as a static one.

## How it runs

Each live image is **one thread** that holds the document and its JavaScript engine (QuickJS) together; the frame thread only gets the finished texture. So a page can never make a frame late: it can only be late itself.

- **Created** when the scene first draws it; **asleep** after a few seconds without being seen, awake again when it stays in sight or comes towards it; **ended** after ten minutes of not being asked for. At most 8 are awake at once (`PLEAMAR_LIVE_VIEWS`), woken ones too; the least recently seen that is not in sight sleeps first. How a view sleeps, and what it loses, is under [Lifecycle](#lifecycle).
- **Hot reload**: when a `file:` the page was made from changes on disk, or the text changes, the view is made again.
- **Painted only when something changed** (a mutation, a focus, an animation), at most once per frame, into strips of 4096 rows like a static document.
- **Painted in parts**: Blitz has no damage of its own for painting, so the view compares the document with what it was at the last paint (every node: its attributes, text, computed style, box, and the shadows and outlines it bleeds out) and paints only the rectangles that differ, only what is on the screen (plus a margin), and uploads only those sub-rectangles to the texture. Anything it cannot follow — a scroll, a selection, a new style sheet, a different scale, a transform, filter, `position: fixed|sticky`, a canvas, an image still loading — repaints everything: it is never wrong, sometimes wide. What was out of sight is painted when it comes into sight. `PLEAMAR_HTML_PAINT=full` paints the whole document each time (to compare, or as an escape hatch). Not followed (it paints whole, assuming nothing): `mix-blend-mode`, `clip-path` and `mask` that reach beyond the box.
- **Timers**: every callback that is due runs as a task of its own with its own budget (up to 200 in a round), so one slow callback is cut alone, and what the ones before it did to the page stays.

## Lifecycle

A view costs what it is doing: one nobody sees costs almost nothing, so a chat with twenty live pieces costs about what twenty native ones do. *Seen* means that some of its box is inside the window and inside every clip over it (the view of a scrolled list), this frame: a view in a row the list does not stamp, scrolled out, cut to nothing or not drawn at all (`opacity: 0`) is not seen. Laying out, measuring or drawing it out of sight wakes nothing. (Something drawn over it does not count: it is still seen.)

| stage | when | what is there | what is not |
| --- | --- | --- | --- |
| **awake** | seen | everything: the document, the engine, the thread, the textures | |
| **light sleep** | unseen for 3 s (`PLEAMAR_LIVE_SLEEP`, seconds) | the thread (waiting), the card's textures, `pleamar.state`, what the scene says meanwhile, a still | the document and the engine: **0 % CPU**, no timers, the page's variables |
| **deep sleep** | unseen for 12 s (`PLEAMAR_LIVE_DEEP`, seconds; `off`: never). One that was never in sight (made for a row far from here) goes on to it as soon as it would sleep lightly | the source (or its file's name), `pleamar.state`, what the scene says meanwhile (64 messages / 4 MB, see below), the theme, the `style:`, the still (compressed: a few KB, never over 512 KB; a page whose picture does not fit leaves none) | the thread and its heap, the textures of the card, the pictures in memory |
| **ended** | not asked for, 10 min (`PLEAMAR_LIVE_END`, seconds) | nothing | its `pleamar.state` too |

**When it wakes.** A view that is down is woken when it has **stayed in sight** for 250 ms (`PLEAMAR_LIVE_DWELL`, seconds): a long list put together again may show, for a frame or two, rows that are nowhere near where they end up, and that wakes nothing. So that a scroll does not have to wait, one that is **coming** is woken before it is seen: hidden no farther than one window (of the list that hides it) from it and nearer than where it stayed put, for those same 250 ms (`PLEAMAR_LIVE_AHEAD`, in windows; `0`: only when seen). One that is near and still is left asleep. With the cap of awake views reached, the least recently seen one that is not in sight goes to light sleep to make room (one that is only coming takes the place of none as near as it is); with all of them in sight, the view waits, showing its picture.

**What shows meanwhile.** A view in light sleep keeps the card's textures. One in deep sleep has its still put back (decoded from its few KB) **in the very frame it comes into sight**, after the drawing and before it is painted: nothing is blank, and nothing moves (the view keeps its last size). A press on a picture that is not awake yet is not heard.

**Waking.** The view is made again from its source (the bytecode cache helps): the document and the scripts run as at the first time, then `ready` or `resume` is told to the scene, then **`pleamar.on("wake", fn)`** (`{ deep: true|false }`; not at the first start), then what the scene said while it slept, in order. The page asks `pleamar.state.get()` for what it kept. Its first picture waits for the scene to say something (and a frame more), 150 ms at most, so that the still is not swapped for a page with its data yet to come.

**What a page loses** while it sleeps, light or deep: every variable that is only in memory, its timers and animation frames, an open `fetch`, `WebSocket`, `EventSource` or program of `pleamar.spawn` (`system` pages: they end with the document), the scroll of its own boxes and the focus. What it keeps: what it put in `pleamar.state.set(obj)`, what is in its files, and what the scene gives it again (`ready` / `resume` / `pleamar.on("wake")`). **`pleamar.on("sleep", fn)`** is told just before the document is put down: the page's last chance to write its state (`pleamar.state.set`) or to leave its picture as it wants the still to show it (the still is made right after).

The stages are kept by the frame thread, with no clock but the one of the scene (a film's is virtual). `PLEAMAR_LIVE_LOG=1` says each change of stage in the log. A page that must not lose its memory when it is unseen should not be a `live` image in a list that scrolls: it is a window of its own.

## Budgets

| | normal | `system` |
| --- | --- | --- |
| memory | 32 MB | 64 MB |
| loading (all scripts) | 2 s | 2 s |
| each task (event, timer, message) | 250 ms | 250 ms |

A task that goes over is **cut**: its changes to the document are undone, the picture stays the last good one, and the log says why. **Three cuts in a row stop the view** («parada»): it keeps its last good picture, tells the logic (`stopped`) and waits for `html.restart("NAME")` or a change of the file. `PLEAMAR_HTML_PATIENCE` (ms) and `PLEAMAR_HTML_MEMORY` (MB) change the budgets, for a test.

## Files and the network

With `live`, a page reads `file:` only **inside the folder of the scene** (no `..`, no symlink that leaves it) and inside the included libraries (`$PLEAMAR_HTML_LIBS`, `~/.config/pleamar/html-libs`). Anything else is refused and listed in `--check-html`. `data:` is always fine. **Network**: none unless a host was granted in the scene's `permissions { hosts: "api.example.com" }` (`"*"` is any host, shown with a warning); a grant is a visible permission, never a ban. With it, `fetch`, `XMLHttpRequest`, `WebSocket` and `EventSource` work against those hosts. A `system` image also gets `pleamar.sys`, `pleamar.run` and `pleamar.spawn` under the scene's other permissions: [A shell in HTML](15-html-shell.md).

## The page and the scene talk

From the page:

```js
pleamar.emit("counted", n);        // → on("html:NAME", fn(event, data)) in Luau, and `event counted` in the scene's rules
pleamar.on("pong", v => …);        // ← html.post("NAME", "pong", v) from Luau
pleamar.state.get() / .set(obj)    // a small value kept while the scene runs (and through a sleep)
pleamar.on("sleep", fn)            // the page is about to be put down: write the state
pleamar.on("wake", fn)             // made again after a sleep ({ deep })
pleamar.theme                      // { scheme, vars } as the scene gave it with html.theme
```

From Luau:

```lua
on("html:app", function(event, data)      -- "ready", "error", "stopped", "resume" come from the machinery
    if event == "ping" then html.post("app", "pong", data * 2) end
end)
html.theme("app", { scheme = "dark", vars = { accent = "#4af" } })
html.restart("app")                        -- a stopped view starts again
```

A link the page does not stop reaches the scene as a markdown text's does (`on("link")`, `event link`).

## A unit mounted more than once

An `html` image of a unit that shows a text of the unit's interface (`text page_file = ""`, `image doc = html from page_file live`) is **one per mount**: each mount shows its own document, with its own view and its own `pleamar.state`. It is named after the mount: `Page.doc@a` for `mount "page.plm" Piece() as a`. The rows of a list that mount it share one interface, so one image.

```lua
on("html:Page.doc", function(event, data, mount) end)  -- every mount's, and which one said it ("a")
on("html:Page.doc@a", function(event, data) end)       -- only that one's
html.post("Page.doc", "pong", 1)                       -- every mount; "Page.doc@a", that one
```

`html.theme` and `html.restart` take either name too. An image that reads nothing of its mount's is one for all of them.

## Input

The pointer, the wheel and the keys go to the page in **document coordinates**, whatever the scene does to the picture. A press on a live image gives it the keyboard until something else is pressed; its keys do not reach the scene's own shortcuts meanwhile.

The keys that type reach `<input>` and `<textarea>` as Blitz takes them (the field edits itself, the page hears `keydown`, `input` and `keyup`; filmed in `tests/html_live.rs`). An **input method** (Wayland text-input) writes into the field the keyboard is in: the view tells the system where the text cursor is, and what the method composes (shown at the cursor, not written), writes and takes back goes to the field. What is left: the method is not told the text around the cursor (so it cannot correct what is already there), and composing is not verified with a real input method.

## Dressing the page: `style:`

`image app = html from page live` + `style: css` lays the text `css` over the document (a `<style>` at the end of `<head>`); when the text changes, the page is dressed again with no new load, and the script keeps its state. A page reads `var(--ola-accent)` and the like.

## Messages while it sleeps

What the scene says with `html.post` to a view that is asleep (light or deep) is kept, in order, and given when it wakes (after `ready` and `wake`). At most 64 messages and 4 MB per view: past that the oldest are let go, and the view is told with a warning in its log («N messages of the scene were let go while the view slept»). `html.theme` is kept as the last one only.

## `--describe`

A document drawn (live or static) shows up in `pleamar --describe` as a node with the role `document`: its **elements** (tag, `id`, classes, a short own text and the box on the scene, up to 600), and its **visible text** as one block for a screen reader (`value` in the accessibility tree). The text of a live view is asked of its own thread, so the first answer may take up to 400 ms.

## `pleamar --check-html FILE.html`

Without a window: runs the page for two seconds on a manual clock (what the network and the system answer is waited for in real time) and prints its size, engine memory, cuts, time to first picture, what it emitted, JS errors **with their line**, refused resources and why a view stopped. A page with `<meta name="pleamar-…">` tags is checked as the shell it is: a `system` view with the permissions its tags ask for, and what it asked of the system is listed (and not done). `--width N` (420), `--seconds S` (2), `--still OUT.png` for a picture. Exit 0 if clean, 1 otherwise.

## Limits of this phase

The cursor does not change over a page; the wheel is forwarded but a page does not scroll itself; composing with a real input method is not verified. Network goes to the hosts a document was granted ([chapter 15](15-html-shell.md)). Tests: `tests/html_live.rs`.
