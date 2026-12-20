// Types of what a live pleamar document (`image X = html from … live`, or `pleamar --html FILE.html`) is given, for
// TypeScript and the editors that read it (`// @ts-check` in a script, or `/// <reference path="pleamar.d.ts" />`).
// `pleamar --js-types > pleamar.d.ts` writes this same file.

/** What a service sends: the same values the scene's logic sees under `sys.watch(name, fn)`. */
type SysValue = null | boolean | number | string | SysValue[] | { [key: string]: SysValue };

interface PleamarSysServices {
  clock: { time: string; date: string; hour: number; minute: number; second: number };
  workspaces: { active: number; list: { id: number; name?: string; windows: number }[] };
  window: { title: string; app_id?: string };
  audio: { volume: number; muted: boolean };
  battery: { present: boolean; percent?: number; charging?: boolean };
  [service: string]: SysValue | { [key: string]: SysValue };
}

interface PleamarSys {
  /**
   * Listen to a service (`"clock"`, `"audio"`, `"battery"`, `"workspaces"`, `"files:path"`, …). `fn` is called with
   * the current value and again at each change. Returns a function that stops listening (`.found` says whether this
   * system has the service). Throws a `PermissionError` if the scene gave no permission: declare it in
   * `<meta name="pleamar-permissions" content='services: "audio"'>` or in the scene's `permissions { … }`.
   */
  watch<K extends keyof PleamarSysServices & string>(name: K, fn: (value: PleamarSysServices[K]) => void): (() => void) & { found: boolean };
  watch(name: string, fn: (value: any) => void): (() => void) & { found: boolean };
  /** Command a service (`"audio.volume"`, `"workspaces.focus"`, `"apps.launch"`, …). Listening is not commanding: `"audio"` and `"audio.volume"` are two permissions. */
  call(name: string, ...args: SysValue[]): void;
  /** Ask a service once. */
  ask(name: string, ...args: SysValue[]): Promise<any>;
}

/** The same options Luau's `run` and `spawn` take. */
interface PleamarRunOptions {
  /** A file to give as standard input, or `"open"` to keep it open for `process.write(text)`. */
  stdin?: string;
  /** Text to give as standard input. */
  input?: string;
  /** Whether standard output is read (default true) and whether the errors are mixed into it (default false). */
  output?: boolean;
  errors?: boolean;
  cwd?: string;
  /** Environment variables to add. The ones that choose which code runs (`LD_PRELOAD`, `PATH`, …) are refused. */
  env?: { [name: string]: string };
}

interface PleamarRunResult {
  /** The standard output, as text (trimmed). */
  out: string;
  /** The exit status. */
  code: number;
  /** True if the output was longer than a page can be given and was cut. */
  cut: boolean;
}

interface PleamarProcess {
  id: number;
  /** Send a signal (`"TERM"` by default). */
  kill(signal?: string): void;
  /** Write to its standard input. */
  write(text: string): void;
  /** Close its standard input. */
  close(): void;
}

interface PleamarScreen {
  /** The monitor this copy of the document is on (`screens: each` makes one document for each monitor). */
  index: number;
  name: string;
  width: number;
  height: number;
  scale: number;
}

interface Pleamar {
  /** Tell the scene (or the window manager): `on("html:NAME", fn(event, data))` in Luau, `event NAME` in the scene's rules. */
  emit(name: string, data?: SysValue): void;
  /** Hear what the scene posts with `html.post("NAME", name, data)`. Returns a function that stops listening. */
  on(name: string, fn: (data: any) => void): () => void;
  off(name: string, fn: (data: any) => void): void;
  once(name: string, fn: (data: any) => void): () => void;
  /** A small value kept while the scene runs. */
  state: { get(): any; set(value: SysValue): void };
  /** The theme the scene gave with `html.theme`. */
  readonly theme: { scheme: string; vars: { [name: string]: string } };
  readonly screen: PleamarScreen;
  /** What the scene gave this document when it was made. */
  readonly data: any;
  ready(): void;

  readonly sys: PleamarSys;
  /** Run a program that the scene's permissions declare (`run: "date"`) and wait for it to end. */
  run(command: string, args?: string[], options?: PleamarRunOptions): Promise<PleamarRunResult>;
  /** Start a program and hear its lines as they come. */
  spawn(command: string, args: string[], onLine: (line: string) => void, onExit?: (code: number) => void, options?: PleamarRunOptions): PleamarProcess;
  spawn(command: string, onLine: (line: string) => void, onExit?: (code: number) => void, options?: PleamarRunOptions): PleamarProcess;
  kill(id: number, signal?: string): void;
  write(id: number, text: string | null): void;
  /** The machines the network may be reached on (`hosts:` in the permissions): `["*"]` is any. */
  readonly hosts: string[];
}

declare const pleamar: Pleamar;

/** Thrown by `pleamar.sys`, `pleamar.run`, `fetch`, … when the scene did not give the permission. The message says how to declare it. */
declare class PermissionError extends Error {}
