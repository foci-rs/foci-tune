import { ApiRequestError } from "./api";
import type {
  ChannelMetrics,
  Filters,
  LadderAxis,
  LadderRequestBody,
  LiveChannel,
  Pattern,
  Run,
  RunKind,
  RunId,
  RunRequestBody,
  RunSetup,
  SessionId,
  SessionView,
} from "./api";
import {
  convertLiveSamples,
  ladderMedians,
  ladderRawProblem,
  maxLadderRepeats,
  maxLadderRuns,
  maxLadderValues,
  maxTrackingSpeeds,
  patternMarginMm,
  pidGainMaxRaw,
  probeMinEdges,
  runStepCount,
} from "./wasm";
import type { BedLimits, LadderEntry, LiveRegime } from "./wasm";

export type RunType = RunSetup["type"];
export type Setup = { stepper: string; pattern: Pattern } & RunSetup;
export type RunBody = RunRequestBody;
export type OuterGains = RunRequestBody["gains"];

export const PID_GAIN_MAX_RAW = pidGainMaxRaw();
export const PATTERN_MARGIN_MM = patternMarginMm();
export const MAX_TRACKING_SPEEDS = maxTrackingSpeeds();
export const PROBE_MIN_EDGES = probeMinEdges();
const MAX_LADDER_VALUES = maxLadderValues();
const MAX_LADDER_REPEATS = maxLadderRepeats();
const MAX_LADDER_RUNS = maxLadderRuns();

export const DEFAULT_PARAMETERS: { [K in RunType]: Extract<RunSetup, { type: K }>["parameters"] } = {
  tracking: { speeds_mm_s: [100, 200, 400], strokes: 8 },
  probe: { speed_mm_s: 195, high_gain: 1.3, segments_between_toggles: 3, strokes: 9 },
  standstill: { rests: 8, dwell_s: 3 },
};

function sameValue(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((v, k) => sameValue(v, b[k]));
  }
  if (typeof a === "object" && typeof b === "object" && a !== null && b !== null) {
    const ka = Object.keys(a);
    const kb = Object.keys(b);
    return (
      ka.length === kb.length &&
      ka.every((k) => sameValue((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k]))
    );
  }
  return false;
}

/** True when `b` cannot continue the session set up as `a`. */
export function nextSession(a: Setup, b: Setup): boolean {
  return (
    a.stepper !== b.stepper ||
    a.type !== b.type ||
    !sameValue(a.pattern, b.pattern) ||
    !sameValue(a.parameters, b.parameters)
  );
}

export interface SessionLink {
  id: SessionId;
  setup: Setup;
}

/** The session a single run joins: the linked one while the setup is unchanged, else none. */
export function sessionForRun(link: SessionLink | null, setup: Setup): SessionId | null {
  return link !== null && !nextSession(link.setup, setup) ? link.id : null;
}

export function setupOfSession(view: SessionView): Setup | null {
  const s = view.session;
  return s === null ? null : setupFromKind(s.stepper, s.pattern, s.kind);
}

/**
 * The session to show when the page has none: the session of the run the engine executes,
 * else the session holding a queued run. An idle engine restores nothing, so an old session is
 * never resumed silently.
 */
export function pickRestoreSession(
  running: SessionId | null,
  queue: RunId[],
  sessions: SessionView[],
): SessionId | null {
  if (running !== null) return running;
  return sessions.find((v) => v.runs.some((r) => queue.includes(r.id)))?.id ?? null;
}

export interface RestoreBasis {
  link: SessionId | null;
  form: string;
}

/** A restore applies only if neither the link nor the form changed while it was fetched. */
export function restoreStillApplies(started: RestoreBasis, now: RestoreBasis): boolean {
  return started.link === now.link && started.form === now.form;
}

/** True when the error says the linked session is gone: not found, or refused as unknown. */
export function isUnknownSession(e: unknown): boolean {
  return (
    e instanceof ApiRequestError && (e.status === 404 || (e.status === 409 && e.message.startsWith("unknown session")))
  );
}

export function runTypeOfKind(kind: RunKind): RunType {
  return "Tracking" in kind ? "tracking" : "Probe" in kind ? "probe" : "standstill";
}

export function setupFromKind(stepper: string, pattern: Pattern, kind: RunKind): Setup {
  if ("Tracking" in kind) return { stepper, pattern, type: "tracking", parameters: kind.Tracking };
  if ("Probe" in kind) return { stepper, pattern, type: "probe", parameters: kind.Probe };
  return { stepper, pattern, type: "standstill", parameters: kind.Standstill };
}

export type Parsed<T> = { ok: true; values: T } | { ok: false; error: string };

export function parseNumberList(text: string, what: string): Parsed<number[]> {
  const parts = text
    .split(",")
    .map((p) => p.trim())
    .filter((p) => p !== "");
  if (parts.length === 0) return { ok: false, error: `${what} needs at least one value` };
  const values: number[] = [];
  for (const part of parts) {
    const v = Number(part);
    if (!Number.isFinite(v)) return { ok: false, error: `${part} is not a number` };
    values.push(v);
  }
  return { ok: true, values };
}

export function parseLadderList(text: string): Parsed<number[]> {
  return parseNumberList(text, "the ladder");
}

export type GainRow = OuterGains & Filters;

export function declaredMetrics(run: Run): ChannelMetrics | null {
  const channels = run.metrics?.channels ?? [];
  return channels.find((c) => c.declared) ?? channels.find((c) => c.channel === run.declared_channel) ?? null;
}

export interface Headline {
  label: string;
  value: number | null;
  unit: string;
  note?: string;
}

/**
 * The headline metric of the declared channel: p99 error at the highest tracking speed, the
 * velocity fit's zeta for a probe, the worst rest torque sd for standstill.
 */
export function headlineMetric(run: Run, type: RunType): Headline {
  const m = declaredMetrics(run);
  switch (type) {
    case "tracking": {
      const top = [...(m?.tracking ?? [])].sort((a, b) => b.speed_mm_s - a.speed_mm_s)[0];
      return {
        label: top === undefined ? "p99" : `p99 at ${top.speed_mm_s} mm/s`,
        value: top?.p99_um ?? null,
        unit: "μm",
      };
    }
    case "probe": {
      const fit = m?.probe?.velocity;
      if (fit?.status === "failed") {
        return { label: "velocity zeta", value: null, unit: "", note: fit.reason };
      }
      return { label: "velocity zeta", value: fit?.zeta ?? null, unit: "" };
    }
    case "standstill": {
      const rate = m?.standstill?.worst_large_transitions_per_s;
      const metric = { label: "worst torque sd", value: m?.standstill?.worst_torque_sd ?? null, unit: "raw" };
      return typeof rate === "number" ? { ...metric, note: `large steps ${formatNumber(rate, 1)}/s` } : metric;
    }
  }
}

export function formatNumber(value: number | null | undefined, digits = 2): string {
  return value === null || value === undefined || !Number.isFinite(value) ? "n/a" : value.toFixed(digits);
}

export interface LadderInput {
  axis: LadderAxis;
  text: string;
  repeats: number;
  floor: number;
  marginal: number;
}

export type Built<T> = { ok: true; body: T } | { ok: false; error: string };

/** The ladder request, checked the way the engine checks it so a refusal shows before posting. */
export function buildLadderRequest(base: RunBody, input: LadderInput): Built<LadderRequestBody> {
  const { session: _session, ...fixed } = base;
  const parsed = parseLadderList(input.text);
  if (!parsed.ok) return parsed;
  const values = parsed.values;
  if (!Number.isInteger(input.repeats) || input.repeats < 1) {
    return { ok: false, error: "repeats must be a whole number of at least 1" };
  }
  if (values.length > MAX_LADDER_VALUES) {
    return { ok: false, error: `values must be at most ${MAX_LADDER_VALUES}` };
  }
  if (input.repeats > MAX_LADDER_REPEATS) {
    return { ok: false, error: `repeats must be at most ${MAX_LADDER_REPEATS}` };
  }
  const runs = values.length * input.repeats;
  if (runs > MAX_LADDER_RUNS) {
    return {
      ok: false,
      error: `a ladder queues at most ${MAX_LADDER_RUNS} runs; this one would queue ${runs}`,
    };
  }
  const rawProblem = ladderRawProblem(values);
  if (rawProblem !== null) return { ok: false, error: rawProblem };
  if (!Number.isFinite(input.floor) || !Number.isFinite(input.marginal)) {
    return { ok: false, error: "floor and marginal must be numbers" };
  }
  return {
    ok: true,
    body: {
      ...fixed,
      axis: input.axis,
      values,
      repeats: input.repeats,
      floor: input.floor,
      marginal: input.marginal,
    },
  };
}

export interface LiveTrace {
  firstTick: number;
  lastTick: number;
  lastPosition: number;
  t_s: number[];
  position_error_um: number[];
  velocity_mm_s: (number | null)[];
  torque: number[];
}

/** Appends one batch of raw samples, keeping the last `windowS` seconds. */
export function appendLive(trace: LiveTrace | null, ch: LiveChannel, regime: LiveRegime, windowS: number): LiveTrace {
  const next: LiveTrace = trace
    ? {
        ...trace,
        t_s: [...trace.t_s],
        position_error_um: [...trace.position_error_um],
        velocity_mm_s: [...trace.velocity_mm_s],
        torque: [...trace.torque],
      }
    : {
        firstTick: ch.ticks[0] ?? 0,
        lastTick: Number.NaN,
        lastPosition: 0,
        t_s: [],
        position_error_um: [],
        velocity_mm_s: [],
        torque: [],
      };
  const previous = Number.isFinite(next.lastTick) ? { tick: next.lastTick, position: next.lastPosition } : null;
  const converted = convertLiveSamples(
    { ticks: ch.ticks, tmcPosition: ch.tmc_position, positionError: ch.position_error },
    regime,
    next.firstTick,
    previous,
  );
  next.t_s.push(...converted.t_s);
  next.position_error_um.push(...converted.position_error_um);
  next.velocity_mm_s.push(...converted.velocity_mm_s);
  next.torque.push(...ch.torque);
  if (ch.ticks.length > 0) {
    next.lastTick = ch.ticks[ch.ticks.length - 1];
    next.lastPosition = ch.tmc_position[ch.tmc_position.length - 1];
  }
  const latest = next.t_s[next.t_s.length - 1] ?? 0;
  const drop = next.t_s.findIndex((t) => t >= latest - windowS);
  if (drop > 0) {
    next.t_s.splice(0, drop);
    next.position_error_um.splice(0, drop);
    next.velocity_mm_s.splice(0, drop);
    next.torque.splice(0, drop);
  }
  return next;
}

export type Column = (number | null)[];
export type AlignedColumns = [number[], ...(number | null | undefined)[][]];

/**
 * Joins tables `[x, ...ys]` onto one sorted x axis. A null y stays null so the plot breaks
 * the line there; a sample a table does not have is undefined so the plot spans it.
 */
export function alignSeries(tables: [Column, ...Column[]][]): AlignedColumns {
  const xs = new Set<number>();
  for (const [x] of tables) for (const v of x) if (v !== null && Number.isFinite(v)) xs.add(v);
  const axis = [...xs].sort((a, b) => a - b);
  const index = new Map(axis.map((v, k) => [v, k]));
  const out: AlignedColumns = [axis];
  for (const [x, ...ys] of tables) {
    for (const y of ys) {
      const col: (number | null | undefined)[] = new Array<number | null | undefined>(axis.length).fill(undefined);
      x.forEach((xv, k) => {
        if (xv === null) return;
        const at = index.get(xv);
        if (at === undefined) return;
        const v = y[k];
        col[at] = v === null || v === undefined || !Number.isFinite(v) ? null : v;
      });
      out.push(col);
    }
  }
  return out;
}

/** `[values, repeat 1, ..., repeat n, median]` for the ladder plot. */
export function ladderPlotData(entries: LadderEntry[], repeats: number): [number[], ...(number | null)[][]] {
  const medians = ladderMedians(entries, repeats);
  const values = medians.map((m) => m.value);
  const byValue = new Map<number, (number | null)[]>();
  for (const e of entries) {
    if (e.value === null) continue;
    byValue.set(e.value, [...(byValue.get(e.value) ?? []), e.metric]);
  }
  const reps = Array.from({ length: repeats }, (_, r) => values.map((v) => byValue.get(v)?.[r] ?? null));
  return [values, ...reps, medians.map((m) => m.median)];
}

/** Keeps each checked run's colour slot; a newly checked run takes the lowest free slot. */
export function assignColors(prev: Map<string, number>, checked: string[]): Map<string, number> {
  const next = new Map<string, number>();
  for (const id of checked) {
    const slot = prev.get(id);
    if (slot !== undefined) next.set(id, slot);
  }
  for (const id of checked) {
    if (next.has(id)) continue;
    const used = new Set(next.values());
    let slot = 0;
    while (used.has(slot)) slot += 1;
    next.set(id, slot);
  }
  return next;
}

export type Limits = BedLimits;

/** Which run of its session the current one is: finished runs before it plus one, out of all that will run. */
export function runPosition(
  runs: { id: string; state: string }[],
  currentId: string,
): { run: number; of: number } | null {
  const counted = runs.filter((r) => r.state !== "skipped" && r.state !== "aborted");
  if (counted.length < 2 || !counted.some((r) => r.id === currentId)) return null;
  return { run: counted.filter((r) => TERMINAL_STATES.has(r.state)).length + 1, of: counted.length };
}

/** The queued runs in the order the engine will take them; ids that are not in the list are dropped. */
export function queueInOrder<T extends { id: string }>(queue: string[], runs: T[]): T[] {
  return queue.flatMap((id) => runs.filter((r) => r.id === id));
}

/**
 * Runs in the order of the sweep: by the value's place in the sweep's own list, repeats of a
 * value side by side in the order they ran. Runs without a known value keep their order, last.
 */
export function sweepOrder<T extends { run: { request: { ladder_value: number | null } } | null }>(
  entries: T[],
  values: number[] | null,
): T[] {
  if (values === null) return entries;
  const place = (e: T) => {
    const v = e.run?.request.ladder_value ?? null;
    const i = v === null ? -1 : values.indexOf(v);
    return i < 0 ? values.length : i;
  };
  return entries
    .map((e, order) => ({ e, order }))
    .sort((a, b) => place(a.e) - place(b.e) || a.order - b.order)
    .map((x) => x.e);
}

/** Number of states a run goes through. */
export const RUN_STEP_COUNT = runStepCount();

/** When the run last entered the motion, in unix milliseconds. */
export function movingStartedMs(steps: { step: string; unix_ms: number }[]): number | undefined {
  return [...steps].reverse().find((s) => s.step === "moving")?.unix_ms;
}

export interface RejectedRun {
  value: number;
  state: string;
  reason: string | null;
  failedChecks: string[];
}

function valueList(values: number[], unit: string): string {
  const shown = values.map(String);
  const list = shown.length === 1 ? shown[0] : `${shown.slice(0, -1).join(", ")} and ${shown[shown.length - 1]}`;
  return unit === "" ? list : `${list} ${unit}`;
}

/** Why a run was rejected or failed, as a clause without a subject; the caller adds the run. */
export function rejectionReason(run: RejectedRun, tested: string, others: string[]): string {
  const moved = others.length === 1 ? others[0] : "Another motor";
  if (run.state === "failed") return `${run.reason ?? "no reason was recorded"}.`;
  if (run.failedChecks.includes("channel_moved")) {
    return `${moved} moved while ${tested} was being tested, so the result can't be trusted.`;
  }
  if (run.failedChecks.includes("baseline_contiguous")) {
    return "the gains changed during the run, so the result can't be trusted.";
  }
  if (run.failedChecks.includes("no_drop_gaps")) return "the recording lost data, so the result can't be trusted.";
  if (run.failedChecks.includes("edge_count")) return "it recorded too few step responses to measure damping.";
  if (run.state === "done") return "the recording shows no clear damping value.";
  return "its result can't be trusted.";
}

function rejectionCause(run: RejectedRun, tested: string, others: string[]): string {
  const reason = rejectionReason(run, tested, others);
  return run.state === "failed" ? `failed: ${reason}` : `was rejected: ${reason}`;
}

/**
 * `rejected` is in sweep order, so its first value is where the sweep stopped.
 */
export function sweepRejectionNotes(input: {
  rejected: RejectedRun[];
  skippedValues: number[];
  unit: string;
  tested: string;
  others: string[];
}): string[] {
  const lines = input.rejected.map((run) => {
    return `The run at ${valueList([run.value], input.unit)} ${rejectionCause(run, input.tested, input.others)}`;
  });
  if (input.skippedValues.length > 0 && input.rejected.length > 0) {
    const first = valueList([input.rejected[0].value], input.unit);
    lines.push(`The sweep stopped after ${first}, so ${valueList(input.skippedValues, input.unit)} did not run.`);
  }
  return lines;
}

const AXIS_UNIT: Record<string, string> = { velocity_i_corner_hz: "Hz" };

/**
 * Unrecognised reasons are shown as they are.
 */
export function skipReasonText(reason: string): string {
  const low = /^ladder stopped: median zeta ([\d.]+) below the floor ([\d.]+) at (\w+) ([\d.]+)$/.exec(reason);
  if (low !== null) {
    const unit = AXIS_UNIT[low[3]];
    return `The sweep stopped after ${low[4]}${unit === undefined ? "" : ` ${unit}`}: its damping, ${low[1]}, was below the stop limit of ${low[2]}.`;
  }
  const unmeasured = /^ladder stopped: damping unassessable at (\w+) ([\d.]+)$/.exec(reason);
  if (unmeasured !== null) {
    const unit = AXIS_UNIT[unmeasured[1]];
    return `The sweep stopped after ${unmeasured[2]}${unit === undefined ? "" : ` ${unit}`} because its damping could not be measured.`;
  }
  return reason;
}

export type PatternMode = "default" | "custom";

const samePattern = (a: Pattern, b: Pattern) =>
  a.start[0] === b.start[0] && a.start[1] === b.start[1] && a.end[0] === b.end[0] && a.end[1] === b.end[1];

/**
 * Whether a stepper's pattern follows the proposal or is typed: always custom without a
 * proposal, otherwise the operator's choice, otherwise custom only when a remembered pattern
 * differs from the proposal.
 */
export function patternMode(
  chosen: PatternMode | undefined,
  proposal: Pattern | null,
  remembered: Pattern | null,
): PatternMode {
  if (proposal === null) return "custom";
  if (chosen !== undefined) return chosen;
  return remembered !== null && !samePattern(remembered, proposal) ? "custom" : "default";
}

export interface PatternStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

const patternKey = (stepper: string) => `foci-tune.pattern.${stepper}`;

function isPoint(v: unknown): v is [number, number] {
  return Array.isArray(v) && v.length === 2 && v.every((n) => typeof n === "number" && Number.isFinite(n));
}

export function loadPattern(storage: PatternStorage | null, stepper: string): Pattern | null {
  try {
    const text = storage?.getItem(patternKey(stepper));
    if (text === null || text === undefined) return null;
    const v = JSON.parse(text) as { start?: unknown; end?: unknown };
    return isPoint(v.start) && isPoint(v.end) ? { start: v.start, end: v.end } : null;
  } catch {
    return null;
  }
}

export function savePattern(storage: PatternStorage | null, stepper: string, pattern: Pattern): void {
  try {
    storage?.setItem(patternKey(stepper), JSON.stringify(pattern));
  } catch {}
}

export function browserStorage(): PatternStorage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export const RECORDING_STATES: ReadonlySet<string> = new Set(["baseline", "recording", "moving", "draining"]);

export const TERMINAL_STATES: ReadonlySet<string> = new Set([
  "done",
  "not_comparable",
  "failed",
  "aborted",
  "skipped",
  "kill_unconfirmed",
  "killed",
]);

export function stateLabel(state: string): string {
  return state.replace(/_/g, " ");
}

/** A run's stage as the operator reads it: a standstill run holds position, so its motion stage is measuring. */
export function runStatusLabel(state: string, type: RunType | undefined): string {
  return state === "moving" && type === "standstill" ? "measuring" : stateLabel(state);
}
