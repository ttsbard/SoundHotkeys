/**
 * The focus of the text fields: what the user types goes into the field instead of a hotkey
 * (`textInputFocus.ts`), the keybinds switched by hand stay what they are, and a recorder
 * that is open when the window goes away stops with it (`KeyRecorder.stopActive`).
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test } from "vitest";
import { click, mountApp, one, raise, settle, type MockTransport } from "./helpers/app";
import KeyRecorder from "../src/renderer/elements/keyRecorder";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp();
});

afterAll(async () => {
	await app.stop();
});

/** Takes the focus off any field and puts the window in front: what every test starts from. */
beforeEach(async () => {
	(document.activeElement as HTMLElement | null)?.blur();
	raise("windowFocusChanged", true);
	await settle();
	app.clearHistory();
});

const searchbox = (): HTMLInputElement => {
	let input = document.querySelector<HTMLInputElement>("#test-text-input");
	if (!input) {
		input = document.createElement("input");
		input.id = "test-text-input";
		input.type = "text";
		document.body.append(input);
	}
	return input;
};
const button = (): HTMLElement => one<HTMLElement>("#button-openSettings");
const settingsForm = "ms-settings";
/** What was said to the backend about the typing, in the order it was said. */
const sentStates = (): unknown[] => app.callsTo("setTextInputActive").map(args => args[0]);

describe("a text field of the focused window", () => {
	test("taking the focus says the typing has the keys", async () => {
		expect(sentStates()).toEqual([]);

		searchbox().focus();
		await settle();
		expect(document.activeElement).toBe(searchbox());
		expect(sentStates()).toEqual([true]);
	});

	test("giving the focus to a button says the keys are free again", async () => {
		searchbox().focus();
		await settle();
		app.clearHistory();

		button().focus();
		await settle();
		expect(document.activeElement).toBe(button());
		expect(sentStates()).toEqual([false]);
	});

	test("the window going away and coming back keeps saying what the field has", async () => {
		searchbox().focus();
		await settle();
		app.clearHistory();

		// Away, the cursor left in the field: the hotkeys of the background come back.
		raise("windowFocusChanged", false);
		await settle();
		expect(sentStates()).toEqual([false]);

		// Back, the cursor where it was: the typing takes the keys again.
		raise("windowFocusChanged", true);
		await settle();
		expect(sentStates()).toEqual([false, true]);
	});
});

describe("the keybinds switched by hand", () => {
	test("stay off across the changes of the focus", async () => {
		click(one("#toggler-enableKeybinds"));
		await settle();
		expect(app.savedSettings().quickActionStates.toggleKeybinds).toBe(false);
		app.clearHistory();

		searchbox().focus();
		await settle();
		button().focus();
		await settle();
		raise("windowFocusChanged", false);
		await settle();
		raise("windowFocusChanged", true);
		await settle();

		// Nothing of the focus has touched what the user switched off.
		expect(app.savedSettings().quickActionStates.toggleKeybinds).toBe(false);
		expect(app.callsTo("executeQuickAction")).toEqual([]);
		expect(app.sentEvents("keybindsStateChanged")).toEqual([]);
	});
});

describe("a key recorder", () => {
	test("stops when the window goes away", async () => {
		click(one("#button-openSettings"));
		await settle();
		const recorder = one<KeyRecorder>(`${settingsForm} ms-keyrecorder`);
		click(recorder);
		await settle();
		expect(recorder.isRecording).toBe(true);
		expect(KeyRecorder.hasActiveRecorder).toBe(true);
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(0);

		// The backend stops the recording on the same event: the recorder follows at once.
		raise("windowFocusChanged", false);
		expect(recorder.isRecording).toBe(false);
		expect(recorder.classList.contains("recording")).toBe(false);
		expect(KeyRecorder.hasActiveRecorder).toBe(false);
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(1);

		// What a test starts from is given back.
		raise("windowFocusChanged", true);
		click(one(`${settingsForm} .settings-back`));
		await settle();
	});
});
