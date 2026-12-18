/**
 * The races of recording a hotkey and of listing the devices while the settings are open
 * (`05-frontend-ui.md` of the fork): the form shows at once and keeps what the user did while
 * the backend answered, and one recorder records at a time.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import { all, byText, choose, click, mountApp, nth, one, recordingSession, reportRecording, settingsButton, settle, textOf, type MockTransport } from "./helpers/app";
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
		app.pressKeys([91]);
		expect(ptt.classList.contains("recording")).toBe(true);

		// The listing arrives: it refills the dropdowns, and nothing else.
		holders[0]!(fullListing);
		await settle();
		expect(isOpen()).toBe(true);
		expect(ptt.classList.contains("recording")).toBe(true);
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(0);
		// The keys heard so far are a preview of the recording, not the value of the field.
		expect(keysOf(ptt)).toEqual(["F13"]);
		expect(ptt.keys).toEqual([]);

		// The last key comes back up: the recording ends by itself, the field has it, and it is
		// saved — with nothing else asked of the user.
		const [progress] = app.sentEvents("keyRecordingProgress");
		reportRecording(progress!.uuid, [91, 107], "completed");
		await settle();
		expect(ptt.classList.contains("recording")).toBe(false);
		expect(ptt.keys).toEqual([91, 107]);
		expect(keysOf(ptt)).toEqual(["F13", "F24"]);
		expect(isOpen()).toBe(true);
		expect(app.callsTo("saveSettings")).toEqual([[{ pttKeys: [91, 107] }]]);
		expect(app.savedSettings().pttKeys).toEqual([91, 107]);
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
		app.pressKeys([56]);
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

	test("shows keys pressed before the backend named the session", async () => {
		app.clearHistory();
		const holders = holdStarts();
		const recorder = recorders()[0]!;
		click(recorder);
		expect(KeyRecorder.hasActiveRecorder).toBe(true);
		// On its way from the backend, before the recorder knows which session is its own.
		reportRecording("early-session", [59]);
		expect(recorder.isRecording).toBe(true);
		// Nothing is shown until the session is known to be this recorder's.
		expect(keysOf(recorder)).toEqual([]);

		holders[0]!(recordingSession("early-session"));
		await settle();
		// The keys heard are a preview of the recording; the field takes them in when it is over.
		expect(recorder.keys).toEqual([]);
		expect(keysOf(recorder)).toEqual(["F1"]);
		expect(KeyRecorder.hasActiveRecorder).toBe(true);

		// Keys of other sessions are not its own.
		reportRecording("another-session", [60]);
		expect(keysOf(recorder)).toEqual(["F1"]);
		expect(recorder.keys).toEqual([]);

		recorder.stop();
		expect(KeyRecorder.hasActiveRecorder).toBe(false);
		expect(app.callsTo("stopKeyRecordingSession")[0]).toEqual(["early-session"]);
	});

	test("forgets keys pressed before a start that was stopped", async () => {
		app.clearHistory();
		const holders = holdStarts();
		const recorder = recorders()[0]!;
		recorder.keys = [42];
		click(recorder);
		reportRecording("early-session", [59]);
		recorder.stop();
		expect(KeyRecorder.hasActiveRecorder).toBe(false);

		holders[0]!(recordingSession("early-session"));
		await settle();
		expect(recorder.keys).toEqual([42]);
		expect(recorder.isRecording).toBe(false);
		// The session the backend opened is closed all the same.
		expect(app.callsTo("stopKeyRecordingSession")).toEqual([["early-session"]]);

		// A stopped recorder takes no progress from sessions it does not hold.
		reportRecording("early-session", [59]);
		expect(recorder.keys).toEqual([42]);
	});

	test("restart keeps progress of B after late A", async () => {
		const h = holdStarts(), r = recorders()[0]!;
		r.keys = [];
		click(r);
		r.stop();
		click(r);
		reportRecording("B", [59]);
		h[0]!(recordingSession("A"));
		await settle();
		h[1]!(recordingSession("B"));
		await settle();
		// The preview of the session that is B's is shown; the field itself still holds nothing.
		expect(keysOf(r)).toEqual(["F1"]);
		expect(r.keys).toEqual([]);
		r.stop();
	});

	test("names F13 to F24", () => {
		const codes = [91, 92, 93, 99, 100, 101, 102, 103, 104, 105, 106, 107];
		expect(codes.map(code => Keys.getKeyName(code))).toEqual([
			"F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
		]);
		expect(Keys.toKeyStringArray([91, 107])).toEqual(["F13", "F24"]);
	});
});

//#endregion

//#region One physical key under two key names (docs/research/1e16e49/gemini/01-recording.org)

/** Numpad1 goes down, Num Lock is pressed and let go under it, and Numpad1 comes up renamed
 * to End: one physical key, of which Windows reports a different `key` than it did as it went
 * down. The pairs the page hears, in the order of the story. */
function numpadStory(key: (type: string, code: string, k?: string) => boolean): void {
	key("keydown", "Numpad1", "1");
	key("keydown", "NumLock", "NumLock");
	key("keyup", "NumLock", "NumLock");
	key("keyup", "Numpad1", "End");
}

describe("one physical key under two key names", () => {
	const press = (type: string, init: KeyboardEventInit): boolean =>
		document.dispatchEvent(new KeyboardEvent(type, { bubbles: true, cancelable: true, ...init }));
	const key = (type: string, code: string, k: string = code): boolean => press(type, { code, key: k });

	beforeEach(async () => {
		vi.restoreAllMocks();
		// A window of its own, whatever the test before left open, and with the fields as they
		// start: the form saves a recording as it ends, and the field is to start empty.
		if (isOpen()) await closeSettings();
		window.actions.saveSettings({ pttKeys: [], quickActionKeys: {} });
		await settle();
		await openSettings();
	});

	test("the hook ends session s with the latched chord [79, 69] whatever the page heard", async () => {
		app.clearHistory();
		const recorder = recorders()[0]!;
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		const holders = holdStarts();
		click(recorder);
		holders[0]!(recordingSession("s", true));
		await settle();
		expect(recorder.isRecording).toBe(true);

		// The hook reports the keys, so the webview decides nothing of the session — not of
		// its keys, and not of its end, whatever the renamed keyup of Numpad1 looks like.
		numpadStory(key);

		// The hook latched the chord [Numpad 1, Num Lock] and ends the session with it, once.
		reportRecording("s", [79, 69], "completed");
		await settle();

		expect(recorder.isRecording).toBe(false);
		expect(KeyRecorder.hasActiveRecorder).toBe(false);
		expect(recorder.keys).toEqual([79, 69]);
		expect(keysOf(recorder)).toEqual(["Numpad 1", "Num Lock"]);
		expect(recorded).toHaveBeenCalledTimes(1);
		expect(recorded).toHaveBeenCalledWith({ keys: [79, 69], previousKeys: [] });
		// The session ended by itself on the backend: the window closes nothing, and what it
		// recorded is saved, with nothing else asked of the user.
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(0);
		expect(app.callsTo("saveSettings")).toEqual([[{ quickActionKeys: { stopSounds: [79, 69] } }]]);
	});

	test("without a hook the webview itself ends the story on the keyup of End, and closes session s", async () => {
		app.clearHistory();
		const recorder = recorders()[0]!;
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		const holders = holdStarts();
		click(recorder);
		holders[0]!(recordingSession("s", false));
		await settle();

		// The keyup is matched by the physical code the key went down under, never coded again
		// from the `key` it carries now: the recording ends with every key back up.
		numpadStory(key);
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([79, 69]);
		expect(keysOf(recorder)).toEqual(["Numpad 1", "Num Lock"]);
		expect(recorded).toHaveBeenCalledTimes(1);
		expect(recorded).toHaveBeenCalledWith({ keys: [79, 69], previousKeys: [] });

		// The window ended the session itself, so it closes it by its id.
		expect(app.callsTo("stopKeyRecordingSession")).toEqual([["s"]]);
		// The given-up report of the session the field is done with changes nothing.
		reportRecording("s", [], "cancelled");
		await settle();
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([79, 69]);
		expect(recorded).toHaveBeenCalledTimes(1);
	});

	test("a completed report before the last keyup ends session s once, and the late keyup ends nothing", async () => {
		app.clearHistory();
		const recorder = recorders()[0]!;
		const recorded = vi.fn();
		recorder.onRecorded.addHandler(recorded);
		const holders = holdStarts();
		click(recorder);
		holders[0]!(recordingSession("s", true));
		await settle();

		key("keydown", "Numpad1", "1");
		reportRecording("s", [79]);
		key("keydown", "NumLock", "NumLock");
		reportRecording("s", [79, 69]);
		key("keyup", "NumLock", "NumLock");

		// The hook ends the session with the chord it latched before Numpad1 was seen up.
		reportRecording("s", [79, 69], "completed");
		await settle();
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([79, 69]);
		expect(recorded).toHaveBeenCalledTimes(1);

		// The keyup that arrives after — renamed to End, as Num Lock left it — and a terminal
		// report behind the one the session had end nothing a second time.
		key("keyup", "Numpad1", "End");
		reportRecording("s", [79, 69], "completed");
		await settle();
		expect(recorder.isRecording).toBe(false);
		expect(recorder.keys).toEqual([79, 69]);
		expect(recorded).toHaveBeenCalledTimes(1);

		// The keys of the page are the page's again: the capture went with the session.
		expect(key("keydown", "KeyA", "a")).toBe(true);
	});
});

//#endregion
