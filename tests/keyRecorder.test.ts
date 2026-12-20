/**
 * The state of the recorder while its field sits in a form:
 * a recording previews without committing; only one that ends by itself commits, and a
 * cancelled one gives the field what it held.
 *
 * The form here is the settings form, which saves a recording as it commits: so each test
 * gives the bindings back it started from before the next one opens the form.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import { all, byText, click, mountApp, one, raise, recordingSession, settle, type MockTransport } from "./helpers/app";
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
async function startSession(recorder: KeyRecorder, uuid: string): Promise<void> {
	const holders = holdStarts();
	click(recorder);
	holders[0]!(recordingSession(uuid));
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

function key(code: string, init: KeyboardEventInit = {}, type = "keydown"): KeyboardEvent {
	const event = new KeyboardEvent(type, { code, bubbles: true, cancelable: true, ...init });
	document.dispatchEvent(event);
	return event;
}

describe("window recording", () => {
	test.each(["ControlLeft", "ControlRight", "already down"])("saves once on K with Ctrl %s", async side => {
		const recorder = ptt();
		await startSession(recorder, "current");
		app.clearHistory();
		if (side !== "already down") key(side, { ctrlKey: true });
		key("KeyK", { ctrlKey: true });
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([29, 37]);
		key("KeyK", { ctrlKey: true, repeat: true });
		key("KeyK", { ctrlKey: true }, "keyup");
		raise("windowFocusChanged", false);
		await settle();
		expect(app.callsTo("saveSettings")).toEqual([[{ pttKeys: [29, 37] }]]);
		expect(app.callsTo("stopKeyRecordingSession")).toEqual([["current"]]);
	});

	test("previews only current modifiers, skips repeats and unsupported keys", async () => {
		const recorder = ptt();
		await startSession(recorder, "mods");
		key("ShiftRight", { shiftKey: true });
		expect(keysOf(recorder)).toEqual(["Shift"]);
		key("AltLeft", { altKey: true, shiftKey: true });
		expect(keysOf(recorder)).toEqual(["Alt", "Shift"]);
		key("ShiftRight", { altKey: true }, "keyup");
		expect(keysOf(recorder)).toEqual(["Alt"]);
		key("AltLeft", {}, "keyup");
		expect(keysOf(recorder)).toEqual([]);
		key("Unidentified");
		key("KeyA", { repeat: true });
		expect(recorder.isRecording).toBe(true);
		key("KeyL", { ctrlKey: true, altKey: true, shiftKey: true, metaKey: true });
		expect(recorder.keys).toEqual([29, 56, 42, 3675, 38]);
	});

	test.each(["Insert", "End", "ArrowDown", "PageDown", "ArrowLeft", "Clear", "ArrowRight",
		"Home", "ArrowUp", "PageUp", "Delete"])("leaves NumPad %s alone", async name => {
		const recorder = ptt();
		await startSession(recorder, "nav");
		const digit = ["Insert", "End", "ArrowDown", "PageDown", "ArrowLeft", "Clear",
			"ArrowRight", "Home", "ArrowUp", "PageUp"].indexOf(name);
		const code = digit < 0 ? "NumpadDecimal" : "Numpad" + digit;
		for (const type of ["keydown", "keyup"]) {
			expect(key(code, { key: name, shiftKey: true }, type).defaultPrevented).toBe(false);
		}
		expect(recorder.isRecording).toBe(true);
		key("Numpad1", { key: "1", shiftKey: true });
		expect(recorder.keys).toEqual([42, 79]);
	});

	test.each([
		["Digit1", 2], ["Numpad1", 79], ["NumpadDecimal", 83], ["NumpadMultiply", 55],
		["NumpadDivide", 3637], ["NumpadAdd", 78], ["NumpadSubtract", 74],
		["End", 207], ["Enter", 28], ["NumpadEnter", 28],
	] as const)("records physical %s with Ctrl", async (code, expected) => {
		await startSession(ptt(), "physical");
		key(code, { ctrlKey: true });
		expect(ptt().keys).toEqual([29, expected]);
	});

	test.each(["blur", "button", "focus", "switch"])("restores the original on %s", async reason => {
		const recorder = ptt();
		await startSession(recorder, "cancel");
		app.clearHistory();
		key("MetaRight", { metaKey: true });
		if (reason === "blur") window.dispatchEvent(new Event("blur"));
		if (reason === "focus") raise("windowFocusChanged", false);
		if (reason === "button") click(recorder);
		if (reason === "switch") click(firstRecorder());
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([29, 47]);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		expect(app.callsTo("stopKeyRecordingSession")).toEqual([["cancel"]]);
	});

	test("Escape during suspension closes only the late session", async () => {
		const holders = holdStarts();
		click(ptt());
		escapeKeyDown();
		escapeKeyUp();
		holders[0]!(recordingSession("late"));
		await settle();
		expect(app.callsTo("stopKeyRecordingSession")).toContainEqual(["late"]);
		expect(isOpen()).toBe(true);
		expect(ptt().keys).toEqual([29, 47]);
	});

	test("the first Escape stops the recording alone, and the form closes on the next one", async () => {
		await startSession(firstRecorder(), "session");
		expect(firstRecorder().isRecording).toBe(true);
		expect(isOpen()).toBe(true);

		escapeKeyDown();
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

});
