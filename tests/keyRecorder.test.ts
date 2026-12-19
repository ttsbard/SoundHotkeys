/**
 * The state of the recorder while its field sits in a form (`docs/roadmaps/02-recording.md`):
 * a recording previews without committing; only one that ends by itself commits, and a
 * cancelled one gives the field what it held.
 *
 * The form here is the settings form, which saves a recording as it commits: so each test
 * gives the bindings back it started from before the next one opens the form.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import { all, byText, click, mountApp, one, raise, recordingSession, reportRecording, settle, type MockTransport } from "./helpers/app";
import type { KeyRecordingSession } from "../src/shared/interfaces";
import { MessageModal } from "../src/renderer/modals";
import KeyRecorder from "../src/renderer/elements/keyRecorder";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp({
		settings: { pttKeys: [29, 47] },
	});
});

afterAll(async () => {
	await app.stop();
});

const form = "ms-settings";
const isOpen = (): boolean => one("#panel-right").classList.contains("settings-open");
const recorders = (): KeyRecorder[] => all<KeyRecorder>(`${form} ms-keyrecorder`);
/** The PTT field, the one that opens with a binding of its own. */
const ptt = (): KeyRecorder => recorders()[5]!;
const firstRecorder = (): KeyRecorder => recorders()[0]!;
const keysOf = (recorder: KeyRecorder): Array<string | undefined> => all(".key", recorder).map(key => key.textContent);
const indicatorOf = (recorder: KeyRecorder): string => recorder.querySelector(".keyrecorder-indicator")?.textContent ?? "";
const clearOf = (recorder: KeyRecorder): HTMLButtonElement => recorder.querySelector<HTMLButtonElement>(".keyrecorder-clear")!;
const openSettings = async (): Promise<void> => {
	click(one("#button-openSettings"));
	await settle();
};
const closeSettings = async (): Promise<void> => {
	click(one(`${form} .settings-back`));
	await settle();
};

/** Holds the next answers of `startKeyRecordingSession`: each call is answered when its holder says so. */
function holdStarts(): Array<(session: KeyRecordingSession) => void> {
	const holders: Array<(session: KeyRecordingSession) => void> = [];
	vi.spyOn(window.actions, "startKeyRecordingSession").mockImplementation(() => new Promise(resolve => {
		holders.push(resolve);
	}));
	return holders;
}

/** Starts a recording on a field and names the session to it, the way the backend does. */
async function startSession(recorder: KeyRecorder, uuid: string, hookAvailable = true): Promise<void> {
	const holders = holdStarts();
	click(recorder);
	holders[0]!(recordingSession(uuid, hookAvailable));
	await settle();
}

const escapeKeyDown = (): void => { document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); };
const escapeKeyUp = (): void => { document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true })); };

beforeEach(async () => {
	vi.restoreAllMocks();
	// A window of its own, whatever the test before left open, and the bindings it started
	// from: what a test before recorded was saved, as the form saves every recording.
	if (isOpen()) await closeSettings();
	window.actions.saveSettings({ pttKeys: [29, 47], quickActionKeys: {} });
	await settle();
	await openSettings();
});

describe("a recording", () => {
	test("when the native hook is available, DOM key events do not hijack the hook result", async () => {
		const recorder = ptt();
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		await startSession(recorder, "native", true);
		app.clearHistory();

		for (const type of ["keydown", "keyup"]) {
			for (const code of ["ShiftLeft", "KeyL"]) {
				document.dispatchEvent(new KeyboardEvent(type, { code, bubbles: true }));
			}
		}
		expect(recorder.isRecording).toBe(true);
		reportRecording("native", [30], "completed");
		expect(recorder.keys).toEqual([30]);
		expect(recorded).toHaveBeenCalledTimes(1);
		expect(app.callsTo("stopKeyRecordingSession")).toEqual([]);
		recorder.onRecorded.removeHandler(recorded);
	});

	test("an empty field offers Assign, previews what it hears, and takes the combination in when it is over", async () => {
		const recorder = recorders()[0]!;
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		expect(recorder.keys).toEqual([]);
		expect(recorder.querySelector<HTMLElement>(".keyrecorder-label")?.textContent).toBe("Not assigned");
		expect(indicatorOf(recorder)).toBe("Assign");
		expect(clearOf(recorder).style.display).toBe("none");

		await startSession(recorder, "session");
		expect(recorder.isRecording).toBe(true);
		expect(recorder.querySelector<HTMLElement>(".keyrecorder-label")?.textContent).toBe("Press a key combination");
		expect(indicatorOf(recorder)).toBe("Cancel");
		// The clear button keeps its place unseen while the recording runs: the keys stay
		// in one area with a right edge that does not move.
		expect(clearOf(recorder).style.visibility).toBe("hidden");
		expect(clearOf(recorder).style.display).toBe("unset");

		// The keys heard while the recording runs are a preview of it, not the value of the field.
		reportRecording("session", [42]);
		expect(keysOf(recorder)).toEqual(["Shift"]);
		expect(recorder.keys).toEqual([]);
		reportRecording("session", [42, 38]);
		expect(keysOf(recorder)).toEqual(["Shift", "L"]);

		// Every key is back up: the recording is over on its own, and the field has the keys.
		reportRecording("session", [42, 38], "completed");
		await settle();
		expect(recorder.isRecording).toBe(false);
		expect(KeyRecorder.hasActiveRecorder).toBe(false);
		expect(recorder.keys).toEqual([42, 38]);
		expect(keysOf(recorder)).toEqual(["Shift", "L"]);
		expect(indicatorOf(recorder)).toBe("Change");
		expect(clearOf(recorder).style.display).toBe("unset");
		expect(clearOf(recorder).style.visibility).toBe("visible");
		expect(recorded).toHaveBeenCalledTimes(1);
		// What the field held when the recording began goes with it: empty here, the field
		// opened without a binding.
		expect(recorded).toHaveBeenCalledWith({ keys: [42, 38], previousKeys: [] });
	});

	test("a cancelled recording gives the field what it held: by the button, by Escape, or when the window loses the focus", async () => {
		for (const cancel of ["button", "escape", "focus"] as const) {
			app.clearHistory();
			const recorder = ptt();
			await startSession(recorder, "session");
			reportRecording("session", [91]);
			expect(keysOf(recorder)).toEqual(["F13"]);
			expect(recorder.classList.contains("recording")).toBe(true);

			if (cancel === "button") click(recorder);
			if (cancel === "escape") {
				escapeKeyDown();
				reportRecording("session", [], "cancelled");
				escapeKeyUp();
			}
			if (cancel === "focus") raise("windowFocusChanged", false);

			expect(recorder.isRecording).toBe(false);
			// The draft is the binding the field was opened with, not what the recording heard.
			expect(recorder.keys).toEqual([29, 47]);
			expect(keysOf(recorder)).toEqual(["Ctrl", "V"]);
			if (cancel !== "escape") {
				// The session the backend held for the recording is closed.
				expect(app.callsTo("stopKeyRecordingSession").at(-1)).toEqual(["session"]);
			}
		}
	});

	test("native cancellation before DOM Escape keeps the editor open", async () => {
		await startSession(firstRecorder(), "early");
		reportRecording("early", [], "cancelled");
		escapeKeyDown();
		escapeKeyUp();
		expect(isOpen()).toBe(true);
		escapeKeyDown();
		escapeKeyUp();
		expect(isOpen()).toBe(false);
	});

	test("the first Escape stops the recording alone, and the form closes on the next one", async () => {
		await startSession(firstRecorder(), "session");
		expect(firstRecorder().isRecording).toBe(true);
		expect(isOpen()).toBe(true);

		escapeKeyDown();
		reportRecording("session", [], "cancelled");
		escapeKeyUp();
		expect(firstRecorder().isRecording).toBe(false);
		expect(isOpen()).toBe(true);

		escapeKeyUp();
		expect(isOpen()).toBe(false);
	});

	test("the first Escape does not close a dialog over the form either", async () => {
		const modal = new MessageModal("A dialog", "With a message.", false);
		void modal.open();
		await settle();

		await startSession(firstRecorder(), "session");
		escapeKeyDown();
		reportRecording("session", [], "cancelled");
		escapeKeyUp();
		// The recording ended alone: the dialog, and the form under it, are both still there.
		expect(firstRecorder().isRecording).toBe(false);
		expect(one("ms-messagemodal")).toBeTruthy();
		expect(isOpen()).toBe(true);

		// The dialog is closed by its own button, and the next Escape is the form's again.
		byText<HTMLElement>("button", "OK", one("ms-messagemodal")).click();
		await settle();
		escapeKeyUp();
		expect(isOpen()).toBe(false);
	});

	test("the Clear button empties the field and tells the form, and its click is not a click to record with", () => {
		const recorder = ptt();
		const cleared = vi.fn();
		recorder.onClear.addHandler(cleared);
		expect(clearOf(recorder).style.display).toBe("unset");
		expect(clearOf(recorder).textContent).toBe("Clear");

		click(clearOf(recorder));
		expect(recorder.keys).toEqual([]);
		expect(keysOf(recorder)).toEqual([]);
		expect(recorder.querySelector<HTMLElement>(".keyrecorder-label")?.textContent).toBe("Not assigned");
		expect(indicatorOf(recorder)).toBe("Assign");
		expect(cleared).toHaveBeenCalledTimes(1);
		// The click stayed with the button: no session was asked for.
		expect(recorder.isRecording).toBe(false);
		expect(KeyRecorder.hasActiveRecorder).toBe(false);
	});

	test("a recording that ends by itself is saved at once: the form opened again shows the binding it recorded", async () => {
		app.clearHistory();
		await startSession(ptt(), "session");
		reportRecording("session", [91, 107], "completed");
		await settle();
		expect(ptt().keys).toEqual([91, 107]);
		// Saved as the recording ended, with nothing else asked of the user.
		expect(app.callsTo("saveSettings")).toEqual([[{ pttKeys: [91, 107] }]]);
		expect(app.savedSettings().pttKeys).toEqual([91, 107]);

		// Closed and opened again: the binding is the one it recorded.
		await closeSettings();
		await openSettings();
		expect(ptt().keys).toEqual([91, 107]);
		expect(keysOf(ptt())).toEqual(["F13", "F24"]);
	});
});

describe("answers of a recording that is over", () => {
	test("progress of a cancelled session is not taken in", async () => {
		app.clearHistory();
		const recorder = recorders()[0]!;
		recorder.keys = [42];
		await startSession(recorder, "session");
		recorder.stop();
		expect(recorder.keys).toEqual([42]);

		// The answer to the start comes after the cancel: the session it named is closed,
		// and nothing of it is shown.
		expect(app.callsTo("stopKeyRecordingSession")).toEqual([["session"]]);
		expect(recorder.isRecording).toBe(false);

		// A report of the abandoned session is not the field's either, completed or not.
		reportRecording("session", [59], "completed");
		await settle();
		expect(recorder.keys).toEqual([42]);
		expect(keysOf(recorder)).toEqual(["Shift"]);
		expect(recorder.isRecording).toBe(false);
		expect(KeyRecorder.hasActiveRecorder).toBe(false);
	});

	test("a field switched to another recorder takes nothing of the one left behind", async () => {
		app.clearHistory();
		const holders = holdStarts();
		const [first, second] = recorders() as [KeyRecorder, KeyRecorder];
		click(first);
		reportRecording("first-session", [59]);

		// The user moves on: the second field starts, the first is stopped.
		click(second);
		await settle();
		expect(first.isRecording).toBe(false);
		expect(second.isRecording).toBe(true);

		// The answer to the start the first asked for comes after: the session is closed,
		// and the field keeps what it had.
		holders[0]!(recordingSession("first-session"));
		await settle();
		expect(first.isRecording).toBe(false);
		expect(keysOf(first)).toEqual([]);
		expect(first.keys).toEqual([]);
		expect(app.callsTo("stopKeyRecordingSession")).toEqual([["first-session"]]);

		// The recording that runs is the second's, and the keys heard are its own.
		holders[1]!(recordingSession("second-session"));
		await settle();
		reportRecording("second-session", [37]);
		expect(keysOf(second)).toEqual(["K"]);
		expect(keysOf(first)).toEqual([]);
		second.stop();
	});
});

describe("the keys the webview hears", () => {
	// When the hook is unavailable (`hookAvailable: false`), the focused webview tracks the
	// physical keys itself and takes the chord in when every key is back up.
	const press = (type: string, init: KeyboardEventInit): boolean =>
		document.dispatchEvent(new KeyboardEvent(type, { bubbles: true, cancelable: true, ...init }));
	const key = (type: string, code: string, k: string = code): boolean => press(type, { code, key: k });

	test("the first key is heard alone and taken in when it is let go", async () => {
		const recorder = recorders()[0]!;
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		await startSession(recorder, "session", false);

		expect(key("keydown", "KeyA", "a")).toBe(false);
		expect(keysOf(recorder)).toEqual(["A"]);
		expect(recorder.keys).toEqual([]);
		expect(recorder.isRecording).toBe(true);

		key("keyup", "KeyA", "a");
		await settle();
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([30]);
		expect(keysOf(recorder)).toEqual(["A"]);
		expect(indicatorOf(recorder)).toBe("Change");
		expect(recorded).toHaveBeenCalledWith({ keys: [30], previousKeys: [] });
		// The recording is over: the session the backend held is closed.
		expect(app.callsTo("stopKeyRecordingSession").at(-1)).toEqual(["session"]);
	});

	test("a modifier alone is a binding too", async () => {
		const recorder = recorders()[0]!;
		await startSession(recorder, "session", false);

		key("keydown", "ControlLeft", "Control");
		expect(keysOf(recorder)).toEqual(["Ctrl"]);
		key("keyup", "ControlLeft", "Control");
		await settle();
		expect(recorder.keys).toEqual([29]);
		expect(keysOf(recorder)).toEqual(["Ctrl"]);
	});

	test("F2 with Shift and F12 is heard in the order pressed and taken in when every key is up", async () => {
		const recorder = recorders()[0]!;
		await startSession(recorder, "session", false);

		key("keydown", "F2");
		expect(keysOf(recorder)).toEqual(["F2"]);
		key("keydown", "ShiftLeft", "Shift");
		key("keydown", "F12");
		expect(keysOf(recorder)).toEqual(["F2", "Shift", "F12"]);

		// The chord stands as long as a key is down, whatever order they go up in.
		key("keyup", "F2");
		expect(recorder.isRecording).toBe(true);
		expect(keysOf(recorder)).toEqual(["F2", "Shift", "F12"]);
		key("keyup", "ShiftLeft", "Shift");
		expect(recorder.isRecording).toBe(true);

		key("keyup", "F12");
		await settle();
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([60, 42, 88]);
		expect(keysOf(recorder)).toEqual(["F2", "Shift", "F12"]);
	});

	test("a keydown repeated by a held key is not heard twice", async () => {
		const recorder = recorders()[0]!;
		await startSession(recorder, "session", false);

		key("keydown", "KeyA", "a");
		press("keydown", { code: "KeyA", key: "a", repeat: true });
		expect(keysOf(recorder)).toEqual(["A"]);
		key("keyup", "KeyA", "a");
		await settle();
		expect(recorder.keys).toEqual([30]);
	});

	test("a key the webview cannot name is not heard", async () => {
		const recorder = recorders()[0]!;
		await startSession(recorder, "session", false);

		key("keydown", "MediaPlayPause");
		expect(keysOf(recorder)).toEqual([]);
		// Its release brings the chord no closer to an end either.
		key("keyup", "MediaPlayPause");
		expect(recorder.isRecording).toBe(true);

		key("keydown", "KeyA", "a");
		key("keyup", "KeyA", "a");
		await settle();
		expect(recorder.keys).toEqual([30]);
	});

	test("the next recording starts from what the field took in, and a cancelled one gives it back", async () => {
		const recorder = recorders()[0]!;
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		await startSession(recorder, "session", false);
		key("keydown", "F2");
		key("keyup", "F2");
		await settle();
		expect(recorder.keys).toEqual([60]);

		// The second recording replaces the first: the one it held goes with the event.
		await startSession(recorder, "session-2", false);
		key("keydown", "ControlLeft", "Control");
		key("keyup", "ControlLeft", "Control");
		await settle();
		expect(recorder.keys).toEqual([29]);
		expect(recorded).toHaveBeenLastCalledWith({ keys: [29], previousKeys: [60] });

		// A recording cancelled by Escape gives the field what it holds now.
		await startSession(recorder, "session-3", false);
		key("keydown", "KeyA", "a");
		expect(keysOf(recorder)).toEqual(["A"]);
		escapeKeyDown();
		escapeKeyUp();
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([29]);
		expect(keysOf(recorder)).toEqual(["Ctrl"]);
	});

	test("Shift + Escape with Shift released before Escape cancels recording and keeps the form open (DOM fallback)", async () => {
		const recorder = ptt();
		await startSession(recorder, "session-dom-shift-esc", false);
		expect(isOpen()).toBe(true);

		key("keydown", "ShiftLeft", "Shift");
		expect(keysOf(recorder)).toEqual(["Shift"]);
		escapeKeyDown();
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([29, 47]);
		expect(keysOf(recorder)).toEqual(["Ctrl", "V"]);
		expect(isOpen()).toBe(true);

		// Releasing Shift then Escape must not close the form; only the next Escape closes it.
		key("keyup", "ShiftLeft", "Shift");
		expect(isOpen()).toBe(true);
		escapeKeyUp();
		expect(isOpen()).toBe(true);

		escapeKeyUp();
		expect(isOpen()).toBe(false);
	});

	test("Numpad1 held across Num Lock toggle finishes when released as End (DOM fallback)", async () => {
		const recorder = recorders()[0]!;
		await startSession(recorder, "session-dom-numpad", false);

		key("keydown", "Numpad1", "1");
		expect(keysOf(recorder)).toEqual(["Numpad 1"]);
		key("keydown", "NumLock", "NumLock");
		key("keyup", "NumLock", "NumLock");
		// After Num Lock toggles off, Windows reports key: "End" for physical Numpad1.
		key("keyup", "Numpad1", "End");
		await settle();

		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([79, 69]);
		expect(keysOf(recorder)).toEqual(["Numpad 1", "Num Lock"]);
		expect(app.callsTo("stopKeyRecordingSession").at(-1)).toEqual(["session-dom-numpad"]);
	});
});

describe("1e16e49 regressions in hook mode", () => {
	const press = (type: string, init: KeyboardEventInit): boolean =>
		document.dispatchEvent(new KeyboardEvent(type, { bubbles: true, cancelable: true, ...init }));
	const key = (type: string, code: string, k: string = code): boolean => press(type, { code, key: k });

	test("Shift + Escape with Shift released before Escape cancels recording and keeps the form open", async () => {
		const recorder = ptt();
		await startSession(recorder, "session-hook-shift-esc", true);
		expect(isOpen()).toBe(true);

		key("keydown", "ShiftLeft", "Shift");
		reportRecording("session-hook-shift-esc", [42]);
		expect(keysOf(recorder)).toEqual(["Shift"]);

		escapeKeyDown();
		reportRecording("session-hook-shift-esc", [], "cancelled");
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([29, 47]);
		expect(keysOf(recorder)).toEqual(["Ctrl", "V"]);
		expect(isOpen()).toBe(true);

		key("keyup", "ShiftLeft", "Shift");
		expect(isOpen()).toBe(true);
		escapeKeyUp();
		expect(isOpen()).toBe(true);

		// Subsequent Escape closes the form normally.
		escapeKeyUp();
		expect(isOpen()).toBe(false);
	});

	test("Numpad1 + Num Lock toggle does not hang when the hook already completed the session", async () => {
		const recorder = recorders()[0]!;
		await startSession(recorder, "session-hook-numpad", true);

		key("keydown", "Numpad1", "1");
		reportRecording("session-hook-numpad", [79]);
		expect(keysOf(recorder)).toEqual(["Numpad 1"]);

		// Hook reports completion even if DOM saw keyup as End (or missed it).
		reportRecording("session-hook-numpad", [79], "completed");
		await settle();

		expect(recorder.isRecording).toBe(false);
		expect(KeyRecorder.hasActiveRecorder).toBe(false);
		expect(recorder.keys).toEqual([79]);
		expect(keysOf(recorder)).toEqual(["Numpad 1"]);

		// Page keyboard capture must be released (not swallowing subsequent keys).
		expect(key("keydown", "KeyA", "a")).toBe(true);
	});

	test("a session has only one outcome even if a second terminal report arrives", async () => {
		const recorder = recorders()[0]!;
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		await startSession(recorder, "session-once", true);

		reportRecording("session-once", [59], "completed");
		reportRecording("session-once", [60], "completed");
		reportRecording("session-once", [], "cancelled");
		await settle();

		expect(recorded).toHaveBeenCalledTimes(1);
		expect(recorder.keys).toEqual([59]);

		// The field took F1 in, and F1 is taken already: the form asks about it in a dialog.
		// The dialog is answered here — the first Escape of the tests after it is not its.
		byText<HTMLElement>(".modal-footer button", "Cancel", one("ms-hotkeyconflictmodal")).click();
		await settle();
	});

	test("Ctrl and F11 appear on keydown before native completion", async () => {
		const recorder = ptt();
		await startSession(recorder, "live");
		key("keydown", "ControlLeft", "Control");
		expect(keysOf(recorder)).toEqual(["Ctrl"]);
		expect(recorder.querySelector<HTMLElement>(".keyrecorder-label")?.style.display).toBe("none");
		key("keydown", "F11");
		reportRecording("live", [29]);
		expect(keysOf(recorder)).toEqual(["Ctrl", "F11"]);
		expect(recorder.keys).toEqual([29, 47]);
		reportRecording("live", [29, 87], "completed");
		expect(recorder.keys).toEqual([29, 87]);
	});

	test("a silent hook allows local recording and Escape cancellation", async () => {
		const recorder = ptt();
		await startSession(recorder, "silent");
		key("keydown", "ControlLeft", "Control");
		key("keydown", "KeyA", "a");
		key("keyup", "KeyA", "a");
		key("keyup", "ControlLeft", "Control");
		await vi.waitFor(() => expect(recorder.isRecording).toBe(false));
		expect(recorder.keys).toEqual([29, 30]);
		await startSession(recorder, "silent-escape");
		escapeKeyDown();
		escapeKeyUp();
		await vi.waitFor(() => expect(recorder.isRecording).toBe(false));
		expect(isOpen()).toBe(true);
	});

	test("Shift down, Escape down, Shift up, Escape up cancels session s and keeps the form for the next Escape alone", async () => {
		app.clearHistory();
		const recorder = ptt();
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		await startSession(recorder, "s", true);
		expect(isOpen()).toBe(true);

		key("keydown", "ShiftLeft", "Shift");
		reportRecording("s", [42]);
		expect(keysOf(recorder)).toEqual(["Shift"]);

		// The hook sees the Escape under Shift and gives the session up; the webview decides
		// nothing of a session the hook reports. The field is what it held before, and the
		// recording kept nothing.
		escapeKeyDown();
		reportRecording("s", [], "cancelled");
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([29, 47]);
		expect(keysOf(recorder)).toEqual(["Ctrl", "V"]);
		expect(recorded).not.toHaveBeenCalled();
		// The session ended on the backend's own word: the window closes nothing.
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(0);

		// Shift goes up, then the Escape that is still down: its keyup is the recorder's, and
		// neither it nor Shift's closes the form.
		key("keyup", "ShiftLeft", "Shift");
		expect(isOpen()).toBe(true);
		escapeKeyUp();
		expect(isOpen()).toBe(true);

		// Only the next press of Escape, held no more, closes the form.
		escapeKeyDown();
		escapeKeyUp();
		expect(isOpen()).toBe(false);
	});

	test("Escape released before Shift keeps the form open all the same, and the next Escape closes it", async () => {
		app.clearHistory();
		const recorder = ptt();
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		await startSession(recorder, "s", true);

		key("keydown", "ShiftLeft", "Shift");
		escapeKeyDown();
		reportRecording("s", [], "cancelled");
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([29, 47]);
		expect(recorded).not.toHaveBeenCalled();

		// The Escape comes up first, then Shift: the swallowed keyup closes nothing.
		escapeKeyUp();
		expect(isOpen()).toBe(true);
		key("keyup", "ShiftLeft", "Shift");
		expect(isOpen()).toBe(true);

		escapeKeyDown();
		escapeKeyUp();
		expect(isOpen()).toBe(false);
	});

	test("a completed report between the press and the release of Escape commits once and still keeps the form", async () => {
		app.clearHistory();
		const recorder = ptt();
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		await startSession(recorder, "s", true);

		key("keydown", "ShiftLeft", "Shift");
		reportRecording("s", [42]);

		// The race of the review the other way round: the Escape is down when the hook's final
		// report arrives — it latched Shift and never saw the Escape. The report is the one
		// judge, and the recording keeps what it latched.
		escapeKeyDown();
		reportRecording("s", [42], "completed");
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([42]);
		expect(keysOf(recorder)).toEqual(["Shift"]);
		expect(recorded).toHaveBeenCalledTimes(1);
		expect(recorded).toHaveBeenCalledWith({ keys: [42], previousKeys: [29, 47] });

		// The Escape is still down: its keyup is swallowed, and the form waits for the next press.
		key("keyup", "ShiftLeft", "Shift");
		escapeKeyUp();
		expect(isOpen()).toBe(true);

		escapeKeyDown();
		escapeKeyUp();
		expect(isOpen()).toBe(false);
	});
});
