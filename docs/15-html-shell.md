# A shell written only in HTML

A bar, a sidebar, a dock, a panel can be **one HTML page** with its CSS and JavaScript — no `.plm`, no Luau. It is a first-class way to write a shell, not a lesser one: pleamar draws it, places its surface, hands it the system and the network it is allowed to reach, and reloads it when its files change. Whoever knows the web writes a shell the way they write a page; whoever prefers `.plm` keeps writing that, and the two mix (a live document is also an image inside a `.plm`, see [Live documents](14-live-html.md)).

```sh
pleamar --html sidebar.html            # run it (a surface, like any shell)
pleamar --html sidebar.html --print-scene   # the .plm those tags mean
pleamar --html sidebar.html --permissions   # what it asks, one line, with ⚠ where it is wide
pleamar --check-html sidebar.html      # without a window: runs it, lists what it asked of the system
pleamar --js-types > pleamar.d.ts      # types for the editor
```

A whole example, with a clock, workspaces, volume, battery and a launcher button, is [`examples/html-sidebar/`](../examples/html-sidebar/sidebar.html).

## The manifest: `<meta>` tags

Everything pleamar needs to place and permit the page is in `<meta name="pleamar-…" content="…">` tags in its `<head>` (`pleamar:surface` works too). The content is written as the `.plm` is: `key: value; key: value`.

| tag | what it says | default |
| --- | --- | --- |
| `pleamar-name` | the scene's name (a window title, the key of its permissions) | the file's name |
| `pleamar-surface` | the surface: `size: 300, full; anchor: left; margin: 8; reserve: 316; level: top; keyboard: …` — any property the `surface { }` block has | `size: 320, full; anchor: left` |
| `pleamar-permissions` | `services: "audio", "audio.*"; run: "wlogout"; env: "HOME"; hosts: "api.example.com"` | none |
| `pleamar-hosts` | the same as `hosts:` above, apart | none |
| `pleamar-screens` | `each` (one document per monitor) or `all` (one, the default) | `all` |
| `pleamar-view` | words of the image: `transparent` (the page's background shows what is behind the surface) | opaque |

`size: 320, full` means 320 wide and the screen's height. `--print-scene` writes exactly the scene that runs, so nothing in it is a mystery: the page is the text of an `image ui = html from page live system`, and the permissions are the scene's `permissions { }`. When the HTML file changes, the scene is made again and the surface moves; the page reloads when anything it was made of changes — the `.html`, a stylesheet it links, a script it loads, an image it reads.

## The system, from JavaScript

The same services the Luau logic has, with the same names, and **the same permission check, in the same words**:

```js
pleamar.sys.watch('audio', a => { vol.value = a.volume * 100 })   // listens; called now and at each change
pleamar.sys.call('audio.volume', 0.3)                             // commands
const apps = await pleamar.sys.ask('apps')                        // asks once
const out = await pleamar.run('date', ['+%H:%M'])                 // {out, code}
const p = pleamar.spawn('journalctl', ['-f'], line => …, code => …)   // p.kill(), p.write(text)
```

- **A page only gets the system if its image says `system`** (`pleamar --html` does). A live page without it is refused, and the refusal says which line is missing.
- **Listening is not commanding**: `"audio"` lets the page know the volume, `"audio.volume"` or `"audio.*"` lets it change it. Declared in `permissions`, or the call throws a `PermissionError` whose message says how to declare it — the very text Luau's `sys.call` gives. An automatic test walks the whole services table asking both languages and compares the refusals.
- **Programs**: `run:` lists what may be launched, as in Luau (`run: "date"`; an interpreter is allowed with its script, as `run: "node tools/usage.js"`). `env` that chooses what code runs (`LD_PRELOAD`…) is refused.
- `pleamar.screen` is `{index, name, width, height, scale}` of the monitor this copy is on.

## The network: a visible permission, not a ban

`fetch`, `XMLHttpRequest` (asynchronous), `WebSocket` and `EventSource` work against **the hosts the scene declares**:

```html
<meta name="pleamar-permissions" content='hosts: "api.open-meteo.com", "localhost:8080"'>
```

- `"host"` any port; `"host:8080"` that port; `"host:*"` any port; **`"*"` any machine** — allowed, shown with a ⚠ in `--permissions`, and in the log when it is used. Loopback (`127.0.0.1`, `localhost`) needs its own grant, so a page cannot poke at your local services unnoticed.
- A redirect is checked again against the grant: a granted host cannot send the page to one that is not.
- Without a grant: `fetch` rejects with *«the scene gives no permission to reach HOST»*, and `--check-html` lists the refused hosts. The request never leaves the machine.
- `fetch('data.json')` (a relative path) reads from the page's own folder, as before, and nothing above it.
- Client: pleamar's own small HTTP/1.1 over `rustls` (bundled roots) and `tungstenite`; HTTP/2 is not spoken. Bodies are capped at 32 MB.

## Window thumbnails and slots

- **Live thumbnails**: with `services: "thumbnails"` and `"thumbnails.want"` (`"thumbnails.live"` to see them move), `<img src="thumbnails:3?12">` names the picture the `thumbnails` service gives for window 3 — `thumbnails.want` says which windows are asked for, the `picture` field of the service says the name. The image is made at the size it is drawn.
- **`<pleamar-slot id="X">`**: a place in the page where a pleamar element is drawn (a native panel, a video, a chat). It is `display: block`; its rectangle goes to the scene as `ui.slot.X.x/.y/.width/.height` facts and as the `slots` event of `html:ui`, so a `.plm` element can follow it. See the limits below.

## One document or one per monitor

`pleamar-screens: all` — one document, one surface across the screens. `each` — a document **and its own JavaScript engine per monitor**, each with its own `pleamar.screen`, so a bar can show each monitor's own workspace. It costs one view per monitor (measured below).

## Hot reload

Save the `.html`, its `.css` or its `.js`: the page is made again within half a second, on the same surface (what `pleamar.state.set` kept is given back). Only the files the page really read are watched.

## Budgets and what is cut

The same as [live documents](14-live-html.md#budgets): 64 MB for a `system` page, 250 ms per task, three cuts stop the view. A page at rest costs 0 % CPU; it sleeps after 3 s unseen (a bar is always seen, so it never sleeps).

## Limits of this phase

- `XMLHttpRequest` is asynchronous only (synchronous `send()` throws). No HTTP/2, no cookies jar, no service workers, no `localStorage` across restarts (`pleamar.state` keeps a value while the scene runs; write a file with `pleamar.sys.call('files.write', …)` for more).
- `image.data` (a pleamar element inside the page) and `live values` are not reachable from JavaScript: the scene's elements and the page talk through `pleamar.emit` and `html.post`.
- A message sent to a page that is asleep is lost; an answer to a call made before it slept is lost too. A shell on a surface never sleeps.
- CSS-only changes make a whole reload (there is no restyle in place).
