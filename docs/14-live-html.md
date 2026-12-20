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

## `pleamar --check-html FILE.html`

Without a window: runs the page for two seconds on a manual clock (what the network and the system answer is waited for in real time) and prints its size, engine memory, cuts, time to first picture, what it emitted, JS errors **with their line**, refused resources and why a view stopped. A page with `<meta name="pleamar-…">` tags is checked as the shell it is: a `system` view with the permissions its tags ask for, and what it asked of the system is listed (and not done). `--width N` (420), `--seconds S` (2), `--still OUT.png` for a picture. Exit 0 if clean, 1 otherwise.

## Limits of this phase

No `Intl`, `TextEncoder`, `URL` or `structuredClone`; the cursor does not change over a page; the wheel is forwarded but a page does not scroll itself; typing into `<input>` and IME are not verified. Tests: `tests/html_live.rs`.
