/**
 * The races of recording a hotkey and of listing the devices while the settings are open
 * (`05-frontend-ui.md` of the fork): the form shows at once and keeps what the user did while
 * the backend answered, and one recorder records at a time.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import { all, byText, choose, click, mountApp, nth, one, recordingSession, settingsButton, settle, textOf, type MockTransport } from "./helpers/app";
import type { AudioDeviceInfo } from "../src/shared/models/dataInterfaces";
import type { KeyRecordingSession } from "../src/shared/interfaces";
import Keys from "../src/shared/keys";
import KeyRecorder from "../src/renderer/elements/keyRecorder";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp();
});

afterAll(async () => {
	await app.stop();
});

const form = "ms-settings";
const isOpen = (): boolean => one("#panel-right").classList.contains("settings-open");
const recorders = (): KeyRecorder[] => all<KeyRecorder>(`${form} ms-keyrecorder`);
const indicatorOf = (recorder: KeyRecorder): string => recorder.querySelector(".keyrecorder-indicator")?.textContent ?? "";
const keysOf = (recorder: KeyRecorder): Array<string | undefined> => all(".key", recorder).map(key => key.textContent);
const options = (dropdown: Element): Array<string | undefined> => all("ms-dropdownitem", dropdown).map(item => item.textContent);
const selected = (dropdown: Element): string => dropdown.querySelector(".dropdown-text")?.textContent ?? "";
const openSettings = async (): Promise<void> => {
	click(one(settingsButton));
	await settle();
};
const closeSettings = async (): Promise<void> => {
	click(one(`${form} .settings-back`));
	await settle();
};

//#region Devices that answer late

/** Holds the next answers of `getAudioDevices`: each call is answered when its holder says so. */
function holdDevices(): Array<(devices?: AudioDeviceInfo[]) => void> {
	const holders: Array<(devices?: AudioDeviceInfo[]) => void> = [];
	vi.spyOn(window.actions, "getAudioDevices").mockImplementation(() => new Promise(resolve => {
		holders.push(devices => resolve(devices ?? []));
	}));
	return holders;
}

//#region The recorder

/** Holds the next answers of `startKeyRecordingSession`: each call is answered when its holder says so. */
function holdStarts(): Array<(session: KeyRecordingSession) => void> {
	const holders: Array<(session: KeyRecordingSession) => void> = [];
	vi.spyOn(window.actions, "startKeyRecordingSession").mockImplementation(() => new Promise(resolve => {
		holders.push(session => resolve(session));
	}));
	return holders;
}
const hasActive = (): boolean => KeyRecorder.hasActiveRecorder;
const closeDialog = async (): Promise<void> => {
	byText<HTMLElement>(".modal-footer button", "OK", one("ms-messagemodal")).click();
	await settle();
};

const fullListing: AudioDeviceInfo[] = [
	{ id: "Speakers", name: "Speakers", isDefault: true },
	{ id: "Headphones", name: "Headphones", isDefault: false },
	{ id: "CABLE Input", name: "CABLE Input", isDefault: false },
];

describe("the devices listed while the settings are open", () => {
	beforeEach(() => {
		vi.restoreAllMocks();
	});

	test("the form shows at once, and a hotkey recorded before the devices answer is kept and saved", async () => {
		const holders = holdDevices();
		await openSettings();
		// Shown with the devices listed when the window loaded, not held back for a fresh listing.
		expect(isOpen()).toBe(true);
		expect(holders).toHaveLength(1);
		expect(options(nth(`${form} ms-dropdown`, 2))).toEqual(["Default", "Speakers", "Headphones", "CABLE Input"]);

		// The hotkey is recorded while the listing is still on its way.
		const ptt = recorders()[5]!;
		click(ptt);
		await settle();
		document.dispatchEvent(new KeyboardEvent("keydown", { code: "ControlLeft", ctrlKey: true }));
		expect(ptt.classList.contains("recording")).toBe(true);

		// The listing arrives: it refills the dropdowns, and nothing else.
		holders[0]!(fullListing);
		await settle();
		expect(isOpen()).toBe(true);
		expect(ptt.classList.contains("recording")).toBe(true);
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(0);
		// The keys heard so far are a preview of the recording, not the value of the field.
		expect(keysOf(ptt)).toEqual(["Ctrl"]);
		expect(ptt.keys).toEqual([]);

		document.dispatchEvent(new KeyboardEvent("keydown", { code: "F24", ctrlKey: true }));
		await settle();
		expect(ptt.classList.contains("recording")).toBe(false);
		expect(ptt.keys).toEqual([29, 107]);
		expect(keysOf(ptt)).toEqual(["Ctrl", "F24"]);
		expect(isOpen()).toBe(true);
		expect(app.callsTo("saveSettings")).toEqual([[{ pttKeys: [29, 107] }]]);
		expect(app.savedSettings().pttKeys).toEqual([29, 107]);
		await closeSettings();
	});

	test("what was picked meanwhile is kept when the listing still has it, and falls back when it does not", async () => {
		app.clearHistory();
		const holders = holdDevices();
		await openSettings();
		choose(nth(`${form} ms-dropdown`, 2), "Headphones");
		choose(nth(`${form} ms-dropdown`, 3), "CABLE Input");

		holders[0]!(fullListing);
		await settle();
		expect(selected(nth(`${form} ms-dropdown`, 2))).toBe("Headphones");
		expect(selected(nth(`${form} ms-dropdown`, 3))).toBe("CABLE Input");

		// The rest of the draft is the user's: the listing does not touch it.
		expect(app.callsTo("setMainDevice")).toHaveLength(0);
		await closeSettings();

		// A device that is gone from the listing gives what is saved.
		const again = holdDevices();
		await openSettings();
		choose(nth(`${form} ms-dropdown`, 2), "Headphones");
		again[0]!([{ id: "Speakers", name: "Speakers", isDefault: true }]);
		await settle();
		expect(selected(nth(`${form} ms-dropdown`, 2))).toBe("Default");
		await closeSettings();
	});

	test("a main device that is gone does not undo the secondary device picked meanwhile", async () => {
		app.clearHistory();
		const holders = holdDevices();
		await openSettings();
		holders[0]!(fullListing);
		await settle();
		await closeSettings();

		const again = holdDevices();
		app.clearHistory();
		await openSettings();
		choose(nth(`${form} ms-dropdown`, 2), "Speakers");
		choose(nth(`${form} ms-dropdown`, 3), "CABLE Input");

		// The listing without the speakers, which still has what was picked for the secondary device.
		again[0]!([{ id: "Headphones", name: "Headphones", isDefault: false }, fullListing[2]!]);
		await settle();
		expect(selected(nth(`${form} ms-dropdown`, 2))).toBe("Default");
		expect(selected(nth(`${form} ms-dropdown`, 3))).toBe("CABLE Input");
		expect(app.callsTo("setSecondaryDevice")).toHaveLength(0);

		// What is saved is what was picked, as it was picked: the list showing the system
		// default for a device that is gone writes nothing over the pick.
		expect(app.callsTo("saveSettings")).toEqual([[{ mainDevice: "Speakers" }]]);
		expect(app.savedSettings()).toMatchObject({ mainDevice: "Speakers", secondaryDevice: "CABLE Input" });
		await closeSettings();
	});

	test("a listing for an opening that ended is ignored", async () => {
		app.clearHistory();
		const holders = holdDevices();
		await openSettings();
		const listedWhenOpened = options(nth(` ms-dropdown`, 2));
		await closeSettings();
		expect(isOpen()).toBe(false);

		await openSettings();
		// The answer to the first opening: the form is a new draft, and does not take it.
		holders[0]!([{ id: "Stale", name: "Stale", isDefault: false }]);
		await settle();
		expect(options(nth(` ms-dropdown`, 2))).toEqual(listedWhenOpened);
		expect(holders).toHaveLength(2);

		// The answer to the opening that is on is taken.
		holders[1]!([{ id: "Fresh", name: "Fresh", isDefault: true }]);
		await settle();
		expect(options(nth(`${form} ms-dropdown`, 2))).toEqual(["Default", "Fresh"]);
		await closeSettings();
	});
});

//#endregion

//#region The recorder

describe("a key recorder", () => {
	beforeEach(async () => {
		vi.restoreAllMocks();
		// A window of its own, whatever the test before left open.
		if (isOpen()) await closeSettings();
		await openSettings();
	});

	test("shows as stopped as soon as it is stopped, before the backend answered", async () => {
		const recorder = recorders()[0]!;
		const idle = indicatorOf(recorder);
		click(recorder);
		await settle();
		expect(recorder.isRecording).toBe(true);
		expect(indicatorOf(recorder)).not.toBe(idle);

		// Synchronous: the click that stops is not waiting on anything.
		let stopped = false;
		recorder.addEventListener("click", () => { stopped = recorder.isRecording; });
		click(recorder);
		expect(stopped).toBe(false);
		expect(recorder.isRecording).toBe(false);
		expect(recorder.classList.contains("recording")).toBe(false);
		expect(indicatorOf(recorder)).toBe(idle);
	});

	test("clears its keys when it is given none", () => {
		const recorder = recorders()[1]!;
		recorder.keys = [42, 29];
		expect(keysOf(recorder)).toEqual(["Shift", "Ctrl"]);
		expect(recorder.querySelector<HTMLElement>(".keyrecorder-label")?.style.display).toBe("none");

		recorder.keys = [];
		expect(all(".key", recorder)).toHaveLength(0);
		expect(recorder.querySelector<HTMLElement>(".keyrecorder-label")?.style.display).toBe("unset");
	});

	test("stops the one that was recording when another starts", async () => {
		app.clearHistory();
		const [first, second] = recorders() as [KeyRecorder, KeyRecorder];
		click(first);
		await settle();
		expect(first.isRecording).toBe(true);

		// Only the keys of the session that runs are shown by the recorder that holds it.
		click(second);
		await settle();
		expect(first.isRecording).toBe(false);
		expect(first.classList.contains("recording")).toBe(false);
		expect(second.isRecording).toBe(true);
		// The session of the first is closed, and it is the first's, not the one just opened.
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(1);
		expect(app.callsTo("stopKeyRecordingSession")[0]![0]).toBeTypeOf("string");
		document.dispatchEvent(new KeyboardEvent("keydown", { code: "AltRight", altKey: true }));
		expect(keysOf(first)).toEqual([]);
		expect(keysOf(second)).toEqual(["Alt"]);

		// Closed, the form stops the one that is recording.
		await closeSettings();
		expect(second.isRecording).toBe(false);
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(2);
	});

	test("does not stay recording when the backend refuses to start a session", async () => {
		app.clearHistory();
		const recorder = recorders()[2]!;
		app.failNext("startKeyRecordingSession", { code: "mock.failed", message: "Refused by the test", retryable: false });
		const warned = vi.spyOn(console, "warn").mockImplementation(() => { /* Expected. */ });
		click(recorder);
		await settle();
		expect(recorder.isRecording).toBe(false);
		expect(recorder.classList.contains("recording")).toBe(false);
		expect(warned).toHaveBeenCalled();
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(0);
		await settle();
		// The user is told, in a dialog with what the backend said.
		const dialog = one("ms-messagemodal");
		expect(textOf(".modal-header", dialog)).toBe("The application reported an unknown error.");
		expect(textOf("p", dialog)).toBe("The application reported an unknown error.");
		expect(hasActive()).toBe(false);
		await closeDialog();
	});

	test("a late start cannot commit into a new session or cancel it", async () => {
		const holders = holdStarts();
		const recorder = recorders()[5]!;
		const before = [...recorder.keys];
		click(recorder);
		document.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyA" }));
		recorder.stop();
		click(recorder);
		holders[1]!(recordingSession("current"));
		await settle();
		holders[0]!(recordingSession("old"));
		await settle();
		expect(app.callsTo("stopKeyRecordingSession")).toContainEqual(["old"]);
		expect(recorder.isRecording).toBe(true);
		expect(recorder.keys).toEqual(before);
		document.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyD", ctrlKey: true }));
		expect(recorder.keys).toEqual([29, 32]);
		expect(app.callsTo("stopKeyRecordingSession")).toContainEqual(["current"]);
	});

	test("names F13 to F24", () => {
		const codes = [91, 92, 93, 99, 100, 101, 102, 103, 104, 105, 106, 107];
		expect(codes.map(code => Keys.getKeyName(code))).toEqual([
			"F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
		]);
		expect(Keys.toKeyStringArray([29, 107])).toEqual(["Ctrl", "F24"]);
	});
});

//#endregion
