#!/usr/bin/env python3
"""Two builds of pleamar, side by side: are the pictures the same, and what does each cost?

    python3 tools/bench/bench.py OLD NEW [--scenes bar,panel,wide] [--repeat N] [--keep]

Each scene of this folder is filmed with both (a virtual clock, so every frame has to be the same,
bit for bit), and then shown by both on a monitor of pleamar-wm's own, headless: a while standing
still and a while moving. CPU is the process's, from the kernel; memory is what is resident and
what is its own (anonymous, swapped or not) at the end of each while; the round, its CPU and the card's
memory are the engine's own words (`PLEAMAR_TIMING=1`). Some four minutes with release builds.

Nothing of the person's is touched: no display, no bus, a home and sockets in the work folder.
"""
import argparse, os, re, shutil, signal, statistics, subprocess, sys, threading, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
KEEP = ["PATH", "LD_LIBRARY_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "LIBGL_ALWAYS_SOFTWARE", "WGPU_BACKEND", "WGPU_ADAPTER_NAME"]
# What is filmed of each scene: the frames a second, the seconds, and what happens in them.
FILMS = {
    "bar": (20, 3, "emit:tick@300 emit:move@600 emit:tick@1300 emit:tick@2300"),
    "panel": (20, 3, "emit:tick@300 emit:move@900 emit:tick@1800"),
    # (Few: a film lays the surfaces far apart, so each frame is 3840×31800.)
    "wide": (5, 3, "emit:tick@500 emit:move@1000 emit:tick@1600"),
}
# Which scenes hear a `tick` while they stand still (a clock does, once a second), and how often
# they hear one while they move.
TICK_STILL = {"bar": 1.0}
TICK_MOVING = {"bar": 1.0, "panel": 1.5, "wide": 1.0}
started = []


def env(work, who):
    home = work / f"home-{who}"
    for d in (".config", ".cache", ".local/share", ".local/state"):
        (home / d).mkdir(parents=True, exist_ok=True)
    e = {k: os.environ[k] for k in KEEP if k in os.environ}
    # A socket's path is 108 bytes at most: through this process's own folder it is always short.
    run = f"/proc/{os.getpid()}/cwd/run"
    e.update(HOME=str(home), XDG_CONFIG_HOME=f"{home}/.config", XDG_CACHE_HOME=f"{home}/.cache", XDG_DATA_HOME=f"{home}/.local/share",
             XDG_STATE_HOME=f"{home}/.local/state", XDG_RUNTIME_DIR=run, PLEAMAR_SOCKETS=f"{run}/{who}", DBUS_SESSION_BUS_ADDRESS=f"unix:path={run}/no-bus",
             PLEAMAR_NO_PORTAL="1", PLEAMAR_NO_SKILL_REFRESH="1")
    (work / "run" / who).mkdir(parents=True, exist_ok=True)
    return e


def stop(p):
    if p.poll() is None:
        os.killpg(p.pid, signal.SIGTERM)
        try:
            p.wait(4)
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, signal.SIGKILL)
            p.wait()


# ── the pictures ──

def film(binary, who, scene, work):
    out = work / "films" / f"{scene}-{who}"
    fps, seconds, script = FILMS[scene]
    cmd = [binary, "--scene", str(HERE / f"{scene}.plm"), "--film", str(out), "--no-hud", "--fps", str(fps), "--seconds", str(seconds), "--mouse", script]
    r = subprocess.run(cmd, env=env(work, who), capture_output=True, text=True)
    if r.returncode:
        sys.exit(f"the film of {scene} with {who} failed:\n{r.stdout[-2000:]}{r.stderr[-2000:]}")
    return sorted(out.glob("*.png"))


def compare(old, new):
    """How many frames differ, and where the first ones do."""
    if len(old) != len(new):
        return f"{len(old)} frames against {len(new)}"
    differ = [(a, b) for a, b in zip(old, new) if a.read_bytes() != b.read_bytes()]
    if not differ:
        return f"{len(old)} frames, all the same"
    try:
        from PIL import Image, ImageChops
    except ImportError:
        return f"{len(differ)} of {len(old)} files differ (python's PIL says where)"
    Image.MAX_IMAGE_PIXELS = None
    where, n = [], 0
    for a, b in differ:
        x, y = Image.open(a).convert("RGBA"), Image.open(b).convert("RGBA")
        if x.size != y.size:
            n += 1
            where.append(f"{a.stem}: {x.size} against {y.size}")
            continue
        d = ImageChops.difference(x, y)
        if not any(hi for _, hi in d.getextrema()):
            continue
        n += 1
        box = [c.getbbox() for c in d.split() if c.getbbox()]
        box = (min(b[0] for b in box), min(b[1] for b in box), max(b[2] for b in box), max(b[3] for b in box))
        where.append(f"{a.stem}: {box[2] - box[0]}×{box[3] - box[1]} at {box[0]},{box[1]}, by up to {max(hi for _, hi in d.getextrema())}")
    if not n:
        return f"{len(old)} frames, all the same"
    return f"{n} of {len(old)} DIFFER · " + " · ".join(where[:3]) + (" · …" if n > 3 else "")


# ── what it costs ──

def monitor(wm, work):
    """pleamar-wm, headless: the name of the display programs connect to."""
    p = subprocess.Popen([wm, "headless", str(HERE / "wm.plm")], env=dict(env(work, "wm"), PLEAMAR_WM_NO_X11="1"), stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, start_new_session=True)
    started.append(p)
    for line in p.stdout:
        if m := re.search(r"WAYLAND_DISPLAY=(\S+)", line):
            threading.Thread(target=lambda: [None for _ in p.stdout], daemon=True).start()
            return m[1]
    sys.exit("the headless pleamar-wm did not start (is it on PATH? --wm says where it is)")


def cpu(pid):
    """Seconds of CPU of a process, all its threads (its clock, as clock_getcpuclockid makes it)."""
    return time.clock_gettime((~pid << 3) | 2)


def memory(pid):
    r = dict(re.findall(r"^(\w+):\s+(\d+) kB", Path(f"/proc/{pid}/smaps_rollup").read_text(), re.M))
    # What was sent to swap is its own too, resident or not.
    return int(r["Rss"]) / 1024, (int(r["Anonymous"]) + int(r["Swap"])) / 1024


def show(binary, who, scene, work, display, a):
    begin = a.settle + a.still
    end = begin + a.moving
    ticks = lambda every, since, until: [since + k * every for k in range(int((until - since) / every))] if every else []
    steps = [f"emit:tick@{t * 1000:.0f}" for t in ticks(TICK_STILL.get(scene), 1.0, begin)] + [f"emit:move@{begin * 1000:.0f}"]
    steps += [f"emit:tick@{t * 1000:.0f}" for t in ticks(TICK_MOVING.get(scene), begin + 0.1, end)]
    e = dict(env(work, who), WAYLAND_DISPLAY=display, PLEAMAR_TIMING="1", PLEAMAR_BENCH_ROUNDS="1")
    log = open(work / f"{scene}-{who}.err", "w")
    p = subprocess.Popen([binary, "--scene", str(HERE / f"{scene}.plm"), "--no-hud", "--mouse", " ".join(steps)], env=e, stdout=subprocess.PIPE, stderr=log, text=True, start_new_session=True)
    started.append(p)
    start, rounds, said = time.monotonic(), [], []

    def read():
        for line in p.stdout:
            if m := re.match(r"bench · round ([\d.]+) ms", line):
                rounds.append((time.monotonic() - start, float(m[1])))
            else:
                said.append(line.rstrip())
    threading.Thread(target=read, daemon=True).start()

    def phase(since, until):
        time.sleep(max(0, start + since - time.monotonic()))
        if p.poll() is not None:
            sys.exit(f"{scene} with {who} ended by itself:\n" + "\n".join(said[-15:]) + Path(log.name).read_text()[-2000:])
        t0, c0 = time.monotonic(), cpu(p.pid)
        time.sleep(max(0, start + until - time.monotonic()))
        c1, t1 = cpu(p.pid), time.monotonic()
        mine = [ms for t, ms in list(rounds) if since <= t < until]
        rss, own = memory(p.pid)
        return {"cpu": 100 * (c1 - c0) / (t1 - t0), "rounds": len(mine) / (until - since), "rss": rss, "own": own}
    r = {}
    for name, (since, until) in {"still": (a.settle, begin - 0.1), "moving": (begin + 0.3, end)}.items():
        for k, v in phase(since, until).items():
            r[f"{name} {k}"] = v
    if not any("first frame" in l for l in said):
        sys.exit(f"{scene} with {who} never painted a frame:\n" + "\n".join(said[-15:]))
    (work / f"{scene}-{who}.log").write_text("\n".join(said))
    for line in said:  # the last of each: what it came to
        if line.startswith("timing · CPU per round: "):
            parts = {k: float(v) for k, v in re.findall(r"(?:· |: )([a-z' ]+?) ([\d.]+)", line.removeprefix("timing ·"))}
            r["round"], r["compose"], r["paint"] = sum(parts.values()), parts.get("compose"), parts.get("paint")
        elif m := re.match(r"timing · card memory: ([\d.]+) MB in use \(([\d.]+) MB", line):
            r["card"], r["card reserved"] = float(m[1]), float(m[2])
    stop(p)
    return r


ROWS = [
    ("still · CPU %", "still cpu", 2), ("still · rounds/s", "still rounds", 1), ("moving · CPU %", "moving cpu", 1), ("moving · rounds/s", "moving rounds", 1),
    ("CPU a round, ms", "round", 2), ("  of it compose", "compose", 2), ("  of it paint", "paint", 2),
    ("RSS still, MB", "still rss", 1), ("anonymous still, MB", "still own", 1), ("RSS moving, MB", "moving rss", 1), ("anonymous moving, MB", "moving own", 1),
    ("card in use, MB", "card", 1), ("card reserved, MB", "card reserved", 1),
]


def table(costs):
    print(f"\n{'':22}" + "".join(f"{s:^32}" for s in costs))
    print(f"{'':22}" + "".join(f"{'old':>9}{'new':>9}{'change':>10}    " for _ in costs))
    for title, key, digits in ROWS:
        line = f"{title:22}"
        for by in costs.values():
            a, b = (statistics.median(v) if (v := [r[key] for r in by[w] if r.get(key) is not None]) else None for w in ("old", "new"))
            cell = lambda v: "—" if v is None else f"{v:.{digits}f}"
            change = f"{100 * (b - a) / a:+.0f} %" if a and b is not None else "—"
            line += f"{cell(a):>9}{cell(b):>9}{change:>10}    "
        print(line.rstrip())


def main():
    o = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    o.add_argument("old"), o.add_argument("new")
    o.add_argument("--scenes", default="bar,panel,wide")
    o.add_argument("--repeat", type=int, default=1, help="run each N times, in turns, and keep the middle one")
    o.add_argument("--settle", type=float, default=6, help="seconds it is given to start")
    o.add_argument("--still", type=float, default=6)
    o.add_argument("--moving", type=float, default=12, help="(the engine says its timing every 300 rounds)")
    o.add_argument("--no-film", action="store_true"), o.add_argument("--no-run", action="store_true")
    o.add_argument("--wm", default="pleamar-wm")
    o.add_argument("--work", type=Path, default=HERE.parents[1] / "target" / "bench", help="where everything is written; emptied first")
    o.add_argument("--keep", action="store_true", help="leave the frames and the logs there")
    a = o.parse_args()
    which = {"old": str(Path(a.old).resolve(strict=True)), "new": str(Path(a.new).resolve(strict=True))}
    scenes = a.scenes.split(",")
    work = a.work.resolve()
    if work.exists() and any(work.iterdir()) and not (work / "run").is_dir():
        sys.exit(f"{work} holds something that is not this bench's")
    shutil.rmtree(work, ignore_errors=True)
    (work / "run").mkdir(parents=True, mode=0o700)
    os.chdir(work)
    try:
        if not a.no_film:
            for s in scenes:
                print(f"{s:6} · {compare(film(which['old'], 'old', s, work), film(which['new'], 'new', s, work))}", flush=True)
        if not a.no_run:
            display = monitor(a.wm, work)
            costs = {s: {"old": [], "new": []} for s in scenes}
            for k in range(a.repeat):
                for s in scenes:
                    # In turns, so that what else the machine does falls on both.
                    for who in ("old", "new") if k % 2 == 0 else ("new", "old"):
                        costs[s][who].append(show(which[who], who, s, work, display, a))
            table(costs)
    finally:
        for p in started:
            stop(p)
        os.chdir("/")
        if not a.keep:
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
