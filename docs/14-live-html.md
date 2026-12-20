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

- **Created** when the scene first draws it; **asleep** (0 % CPU, memory kept) after 3 s without being seen, awake again when seen; **ended** after a minute of not being asked for. At most 8 are awake at once (`PLEAMAR_LIVE_VIEWS`); the oldest unseen sleeps first.
- **Hot reload**: when a `file:` the page was made from changes on disk, or the text changes, the view is made again.
- **Painted only when something changed** (a mutation, a focus, an animation), at most once per frame, into strips of 4096 rows like a static document.
- **Painted in parts**: Blitz has no damage of its own for painting, so the view compares the document with what it was at the last paint (every node: its attributes, text, computed style, box, and the shadows and outlines it bleeds out) and paints only the rectangles that differ, only what is on the screen (plus a margin), and uploads only those sub-rectangles to the texture. Anything it cannot follow — a scroll, a selection, a new style sheet, a different scale, a transform, filter, `position: fixed|sticky`, a canvas, an image still loading — repaints everything: it is never wrong, sometimes wide. What was out of sight is painted when it comes into sight. `PLEAMAR_HTML_PAINT=full` paints the whole document each time (to compare, or as an escape hatch). Not followed (it paints whole, assuming nothing): `mix-blend-mode`, `clip-path` and `mask` that reach beyond the box.
- **Timers**: every callback that is due runs as a task of its own with its own budget (up to 200 in a round), so one slow callback is cut alone, and what the ones before it did to the page stays.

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
pleamar.state.get() / .set(obj)    // a small value kept while the scene runs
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

## Input

The pointer, the wheel and the keys go to the page in **document coordinates**, whatever the scene does to the picture. A press on a live image gives it the keyboard until something else is pressed; its keys do not reach the scene's own shortcuts meanwhile.

The keys that type reach `<input>` and `<textarea>` as Blitz takes them (the field edits itself, the page hears `keydown`, `input` and `keyup`; filmed in `tests/html_live.rs`). An **input method** (Wayland text-input) writes into the field the keyboard is in: the view tells the system where the text cursor is, and what the method composes (shown at the cursor, not written), writes and takes back goes to the field. What is left: the method is not told the text around the cursor (so it cannot correct what is already there), and composing is not verified with a real input method.

## Dressing the page: `style:`

`image app = html from page live` + `style: css` lays the text `css` over the document (a `<style>` at the end of `<head>`); when the text changes, the page is dressed again with no new load, and the script keeps its state. A page reads `var(--ola-accent)` and the like.

## Messages while it sleeps

What the scene says with `html.post` to a view that is asleep is kept, in order, and given when it wakes (after `ready`). At most 64 messages and 4 MB per view: past that the oldest are let go, and the view is told with a warning in its log («N messages of the scene were let go while the view slept»). `html.theme` is kept as the last one only.

## `--describe`

A document drawn (live or static) shows up in `pleamar --describe` as a node with the role `document`: its **elements** (tag, `id`, classes, a short own text and the box on the scene, up to 600), and its **visible text** as one block for a screen reader (`value` in the accessibility tree). The text of a live view is asked of its own thread, so the first answer may take up to 400 ms.

## `pleamar --check-html FILE.html`

Without a window: runs the page for two seconds on a manual clock (what the network and the system answer is waited for in real time) and prints its size, engine memory, cuts, time to first picture, what it emitted, JS errors **with their line**, refused resources and why a view stopped. A page with `<meta name="pleamar-…">` tags is checked as the shell it is: a `system` view with the permissions its tags ask for, and what it asked of the system is listed (and not done). `--width N` (420), `--seconds S` (2), `--still OUT.png` for a picture. Exit 0 if clean, 1 otherwise.

## Limits of this phase

The cursor does not change over a page; the wheel is forwarded but a page does not scroll itself; composing with a real input method is not verified. Network goes to the hosts a document was granted ([chapter 15](15-html-shell.md)). Tests: `tests/html_live.rs`.
