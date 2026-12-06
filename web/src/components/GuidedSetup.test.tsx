import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";
import { ApiRequestError, putTuneSetup, type PrinterView, type StepperView, type Tune } from "@/api";
import { browserStorage, savePattern } from "@/tune";
import { GuidedSetup } from "./GuidedSetup";

vi.mock("@/api", async (orig) => ({
  ...(await orig<typeof import("@/api")>()),
  postTune: vi.fn(),
  putTuneSetup: vi.fn(async () => ({})),
  getTune: vi.fn(async () => ({ state: "Abandoned", steps: [] })),
}));

const stepper = (name: string, axis: string): StepperView =>
  ({
    name,
    mcu: "m",
    channel: 0,
    serial: "s",
    kinematics: "corexy",
    motor_rotation_distance_mm: 40,
    axis,
    position_min: 0,
    position_max: 300,
    encoder_ppr: 4096,
    electrical_model_present: true,
    config_gains: {
      position_p: 800,
      position_i: 0,
      velocity_p: 1000,
      velocity_i: 50,
      velocity_filter_hz: 500,
      torque_filter_hz: 1000,
      position_filter_hz: 500,
      flux_filter_hz: 1000,
    },
    unusable: null,
    proposal: { pattern: { start: [50, 50], end: [250, 250] }, refusal: null },
  }) as StepperView;

const printer = {
  steppers: [stepper("stepper_x", "x"), stepper("stepper_y", "y")],
  preconditions: [],
  moonraker: { max_velocity: 500, max_accel: 0 },
} as unknown as PrinterView;

beforeEach(() => {
  const data = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, v),
  });
});

test("the noise limit is editable only while the standstill noise check is on", () => {
  render(<GuidedSetup printer={printer} onCreated={() => undefined} />);
  expect(screen.getByRole("spinbutton", { name: "Noise limit (times the baseline)" })).toBeDisabled();
  fireEvent.click(screen.getByRole("switch", { name: "Check noise at standstill" }));
  expect(screen.getByRole("spinbutton", { name: "Noise limit (times the baseline)" })).toBeEnabled();
});

test("a remembered path that moves the other motor is flagged, held back and can be fixed", () => {
  savePattern(browserStorage(), "stepper_x", { start: [50, 50], end: [250, 100] });
  render(<GuidedSetup printer={printer} onCreated={() => undefined} />);
  expect(screen.getByText(/stepper_y would move/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Next" })).toBeDisabled();
  fireEvent.click(screen.getByRole("button", { name: "Fix the path" }));
  expect(screen.queryByRole("button", { name: "Fix the path" })).toBeNull();
  expect(screen.getByRole("button", { name: "Next" })).toBeEnabled();
});

const withLimits = (maxVelocity: number, maxAccel: number) =>
  ({ ...printer, moonraker: { max_velocity: maxVelocity, max_accel: maxAccel } }) as unknown as PrinterView;
const speedsBox = () => screen.getByRole("textbox", { name: "Test speeds (mm/s)" });
const RAISE_LINE = "Raising the velocity limit to match the highest speed";

test("the raise line shows only when the highest speed is above the velocity limit", () => {
  render(<GuidedSetup printer={withLimits(300, 3000)} onCreated={() => undefined} />);
  expect(screen.queryByText(RAISE_LINE)).toBeNull();
  fireEvent.change(speedsBox(), { target: { value: "100, 200, 600" } });
  expect(screen.getByText(RAISE_LINE)).toBeInTheDocument();
});

test("the raise line stays away while the limit is within reach", () => {
  render(<GuidedSetup printer={withLimits(600, 3000)} onCreated={() => undefined} />);
  fireEvent.change(speedsBox(), { target: { value: "100, 200, 600" } });
  expect(screen.queryByText(RAISE_LINE)).toBeNull();
});

test("speeds that are short on cruise are listed with their cruise", () => {
  render(<GuidedSetup printer={withLimits(5000, 2000)} onCreated={() => undefined} />);
  fireEvent.change(speedsBox(), { target: { value: "100, 800, 1200" } });
  const note = screen.getByText(/Short on cruise/);
  expect(note).toHaveTextContent("800 mm/s leaves 123 mm (43%)");
  expect(note).toHaveTextContent("1200 mm/s leaves 0 mm (0%)");
  expect(note).not.toHaveTextContent(/\b100 mm\/s/);
});

test("no cruise note shows when every speed has room", () => {
  render(<GuidedSetup printer={withLimits(5000, 20000)} onCreated={() => undefined} />);
  fireEvent.change(speedsBox(), { target: { value: "100, 800, 1200" } });
  expect(screen.queryByText(/Short on cruise/)).toBeNull();
});

test("more than three speeds can be run", () => {
  render(<GuidedSetup printer={printer} onCreated={() => undefined} />);
  fireEvent.change(speedsBox(), { target: { value: "100, 200, 300, 400, 500" } });
  expect(screen.getByRole("button", { name: "Next" })).toBeEnabled();
});

test("the path starts on the default and offers a custom one", () => {
  render(<GuidedSetup printer={printer} onCreated={() => undefined} />);
  expect(screen.getByRole("combobox", { name: "Path" })).toHaveTextContent("Default");
});

test("the test speeds start at 100, 200 and 400 mm/s", () => {
  render(<GuidedSetup printer={printer} onCreated={() => undefined} />);
  expect(screen.getByRole("textbox", { name: "Test speeds (mm/s)" })).toHaveValue("100, 200, 400");
});

test("the noise check switch sits in the same input group as the noise limit, before it", () => {
  render(<GuidedSetup printer={printer} onCreated={() => undefined} />);
  const group = screen
    .getByRole("spinbutton", { name: "Noise limit (times the baseline)" })
    .closest("[data-slot=input-group]") as HTMLElement;
  expect(group).not.toBeNull();
  const toggle = within(group).getByRole("switch", { name: "Check noise at standstill" });
  const input = within(group).getByRole("spinbutton");
  expect(toggle.compareDocumentPosition(input) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

test("the low-damping switch says what it changes and why it starts off", () => {
  render(<GuidedSetup printer={printer} onCreated={() => undefined} />);
  const toggle = screen.getByRole("switch", { name: "Include low-damping gains" });
  expect(toggle).not.toBeChecked();
  expect(screen.getByText(/never recommended/i)).toBeInTheDocument();
  expect(screen.getByText(/close to instability/i)).toBeInTheDocument();
});

test("the step-response warning belongs to the probe settings, not the path card", () => {
  render(<GuidedSetup printer={printer} onCreated={() => undefined} />);
  fireEvent.change(screen.getByRole("spinbutton", { name: "Passes" }), { target: { value: "2" } });
  const hint = screen.getByText(/step responses/i);
  expect(hint.closest("section")).toHaveAccessibleName("Tune setup");
  expect(within(screen.getByRole("region", { name: "Path" })).queryByText(/step responses/i)).toBeNull();
});

test("the gain-change spacing warning sits with the probe settings too", () => {
  render(<GuidedSetup printer={printer} onCreated={() => undefined} />);
  fireEvent.change(screen.getByRole("spinbutton", { name: "Speed (mm/s)" }), { target: { value: "400" } });
  fireEvent.change(screen.getByRole("spinbutton", { name: "Moves between gain changes" }), { target: { value: "3" } });
  const note = screen.getByText(/apart; the fit needs/i);
  expect(note.closest("section")).toHaveAccessibleName("Tune setup");
});

const recorded = {
  id: "t1",
  setup: {
    stepper: "stepper_x",
    speeds_mm_s: [50, 100],
    pattern: { start: [60, 60], end: [160, 160] },
    probe: { speed_mm_s: 200, high_gain: 1.4, segments_between_toggles: 6, strokes: 9 },
    tracking_strokes: 5,
    standstill: { rests: 4, dwell_s: 2 },
    gates: { damping_floor: 0.03, marginal: 0.06, standstill_factor: 3 },
    include_marginal: true,
  },
} as unknown as Tune;

test("a tune's setup opens with the recorded values and a fixed stepper", () => {
  render(<GuidedSetup printer={printer} tune={recorded} onSaved={() => undefined} />);
  expect(screen.getByRole("textbox", { name: "Test speeds (mm/s)" })).toHaveValue("50, 100");
  expect(screen.getByRole("spinbutton", { name: "Boost factor" })).toHaveValue(1.4);
  expect(screen.getByRole("spinbutton", { name: "Damping stop limit" })).toHaveValue(0.03);
  expect(screen.getByRole("switch", { name: "Check noise at standstill" })).toBeChecked();
  expect(screen.getByRole("spinbutton", { name: "Noise limit (times the baseline)" })).toHaveValue(3);
  expect(screen.getByRole("switch", { name: "Include low-damping gains" })).toBeChecked();
  expect(screen.getByRole("combobox", { name: "Stepper" })).toBeDisabled();
});

test("Next saves the edited setup to the tune and reports it", async () => {
  const onSaved = vi.fn();
  render(<GuidedSetup printer={printer} tune={recorded} onSaved={onSaved} />);
  fireEvent.change(screen.getByRole("textbox", { name: "Test speeds (mm/s)" }), { target: { value: "50, 100, 200" } });
  fireEvent.click(screen.getByRole("button", { name: "Next" }));
  await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1));
  expect(putTuneSetup).toHaveBeenCalledWith(
    "t1",
    expect.objectContaining({
      stepper: "stepper_x",
      speeds_mm_s: [50, 100, 200],
      include_marginal: true,
      gates: { damping_floor: 0.03, marginal: 0.06, standstill_factor: 3 },
    }),
  );
});

test("a read-only setup shows the values, locks every control and has no Next", () => {
  render(<GuidedSetup printer={printer} tune={recorded} readOnly onSaved={() => undefined} />);
  expect(screen.getByRole("textbox", { name: "Test speeds (mm/s)" })).toBeDisabled();
  for (const field of screen.getAllByRole("spinbutton")) expect(field).toBeDisabled();
  expect(screen.getByRole("switch", { name: "Include low-damping gains" })).toBeDisabled();
  expect(screen.queryByRole("button", { name: "Next" })).toBeNull();
});

test("saving the setup of a tune that is already over explains it", async () => {
  vi.mocked(putTuneSetup).mockRejectedValueOnce(new ApiRequestError(409, "the tune is already over"));
  const tune = { ...recorded, state: "Ready", steps: [] } as unknown as Tune;
  render(<GuidedSetup printer={printer} tune={tune} onSaved={() => undefined} />);
  fireEvent.click(screen.getByRole("button", { name: "Next" }));
  expect(await screen.findByText(/already abandoned, so its setup can't change any more/i)).toBeInTheDocument();
});

test("while foci-tune is unreachable Next is disabled and the bar says why", () => {
  render(<GuidedSetup printer={printer} offline onCreated={() => undefined} />);
  expect(screen.getByRole("button", { name: "Next" })).toBeDisabled();
  expect(screen.getAllByText("Reconnecting to foci-tune.").length).toBeGreaterThan(0);
});
