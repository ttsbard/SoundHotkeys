/**
 * A recording that is taken already (`docs/roadmaps/02-recording.md`): the editors and the
 * settings form ask what becomes of the bindings it runs into — keep both, reassign, or give
 * the recording up. Nothing outside the form changes until the form saves; a cancelled form
 * leaves every binding as it is. The settings form saves as the change is made: there, what a
 * "Reassign" named outside the settings is cleared once that write went through.
 *
 * The tests share one window, so the bindings they change are ledgered: each test says what
 * it leaves behind for the next one.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import KeyRecorder from "../src/renderer/elements/keyRecorder";
import type { KeyRecordingSession } from "../src/shared/interfaces";
import { GroupModal, SoundboardModal } from "../src/renderer/modals";
import {
	all, byText, click, holdSaves, mountApp, one, recordingSession, reportRecording, settle, soundItem, textOf,
	type MockSeedSoundboard, type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

/** A library with one combination on several kinds of binding to run into: sounds, a sound in
 * a group, a soundboard of its own, and a quick action in the settings. */
const conflictSeed: MockSeedSoundboard[] = [
	{
		name: "Default", uuid: "board-default", children: [
			{ sound: "Applause", uuid: "s-applause", keys: [59] },
			{ sound: "Laugh", uuid: "s-laugh", keys: [91] },
			{ sound: "Drum roll", uuid: "s-drum", keys: [60] },
			{
				group: "Reactions", uuid: "g-reactions", mode: "sequence", children: [
					{ sound: "reaction_01", uuid: "r1", keys: [87] },
				],
			},
		],
	},
	{ name: "Field", uuid: "board-field", keys: [88], children: [{ sound: "Siren", uuid: "s-siren" }] },
];

beforeAll(async () => {
	app = await mountApp({
		soundboards: conflictSeed,
		settings: { quickActionKeys: { stopSounds: [29, 57] } },
	});
});

afterAll(async () => {
	await app.stop();
});

const soundEditor = "ms-soundmodal";
const groupEditor = "ms-groupmodal";
const soundboardEditor = "ms-soundboardmodal";
const settingsForm = "ms-settings";

/** The command of an open card menu by what it says: the icon of the item is not the label. */
const cardMenuItem = (menu: Element, label: string): HTMLButtonElement => {
	const item = all<HTMLButtonElement>("button", menu)
		.find(candidate => candidate.querySelector("span")?.textContent === label);
	if (!item) throw new Error(`The card menu has no "${label}".`);
	return item;
};

const openSoundEditor = async (name: string): Promise<void> => {
	soundItem(name).dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
	await settle();
	// The card menu opens; its edit command opens the editor.
	click(cardMenuItem(one(".card-context-menu"), "Edit"));
	await settle();
	expect(one(soundEditor)).toBeDefined();
};

/** Closes an editor over its Close button and waits past the closing animation. */
const closeEditor = async (selector: string): Promise<void> => {
	click(byText<HTMLButtonElement>("button", "Close", one(selector)));
	await settle();
	const confirm = document.querySelector("ms-confirmmodal");
	if (confirm) click(byText<HTMLButtonElement>("button", "Discard", one(".modal-footer", confirm)));
	await gone(selector);
};

/** Waits past the closing animation of a dialog and fails while it is still there. */
const gone = async (selector: string): Promise<void> => {
	await new Promise(resolve => setTimeout(resolve, 350));
	expect(document.querySelector(selector)).toBeNull();
};

const dialog = (): HTMLElement => one("ms-hotkeyconflictmodal");

/** Answers the conflict dialog with its button of that name, and waits until it is gone. */
const choose = async (label: string): Promise<void> => {
	click(byText<HTMLButtonElement>("button", label, dialog()));
	await gone("ms-hotkeyconflictmodal");
};

/** Escape on the document: the dialog answers "Cancel" with it. */
const escapeDialog = async (): Promise<void> => {
	document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true }));
	await settle();
};

const dialogGone = (): Promise<void> => gone("ms-hotkeyconflictmodal");

/** Starts a recording on a field and completes it with this combination, the way the backend
 * ends a session once every key is back up. */
async function record(recorder: KeyRecorder, combination: number[]): Promise<void> {
	vi.restoreAllMocks();
	const holders: Array<(session: KeyRecordingSession) => void> = [];
	vi.spyOn(window.actions, "startKeyRecordingSession").mockImplementation(() => new Promise(resolve => {
		holders.push(resolve);
	}));
	click(recorder);
	holders[0]!(recordingSession("conflict-session"));
	await settle();
	reportRecording("conflict-session", combination, "completed");
	await settle();
}

const keysOfPlayable = async (uuid: string): Promise<number[]> => (await window.actions.getPlayable(uuid))!.data.keys;
const clearOf = (recorder: KeyRecorder): HTMLButtonElement => recorder.querySelector<HTMLButtonElement>(".keyrecorder-clear")!;

const isOpenSettings = (): boolean => one("#panel-right").classList.contains("settings-open");
const openSettings = async (): Promise<void> => {
	click(one("#button-openSettings"));
	await settle();
};
const closeSettings = async (): Promise<void> => {
	click(one(`${settingsForm} .settings-back`));
	await settle();
};
/** The fields of the quick actions, in the order the form builds them; the push-to-talk field
 * is the last one and takes part in nothing. */
const quickRecorder = (index: number): KeyRecorder => all<KeyRecorder>(`${settingsForm} ms-keyrecorder`)[index]!;

beforeEach(async () => {
	vi.restoreAllMocks();
	// A window of its own, whatever the test before left open.
	if (isOpenSettings()) await closeSettings();
});

describe("the editor of a sound", () => {
	test("recording the combination the item holds already is no conflict", async () => {
		await openSoundEditor("Applause");
		const recorder = one<KeyRecorder>(`${soundEditor} ms-keyrecorder`);
		await record(recorder, [59]);

		// No dialog: the field is the binding's own, and nothing else holds the combination.
		expect(document.querySelector("ms-hotkeyconflictmodal")).toBeNull();
		expect(recorder.keys).toEqual([59]);
		await closeEditor(soundEditor);
	});

	test("the dialog names what holds the combination and where it sits, and \"Keep both\" keeps both", async () => {
		await openSoundEditor("Laugh");
		const recorder = one<KeyRecorder>(`${soundEditor} ms-keyrecorder`);
		await record(recorder, [59]);

		// "Applause" of the soundboard "Default".
		const text = dialog().textContent ?? "";
		expect(text).toContain("Applause");
		expect(text).toContain("Default");

		await choose("Keep both");
		// The recording stays in the field, and the binding it ran into is not touched.
		expect(recorder.keys).toEqual([59]);
		expect(await keysOfPlayable("s-applause")).toEqual([59]);

		click(byText<HTMLButtonElement>("button", "Save", one(soundEditor)));
		await gone(soundEditor);
		// Both bindings hold the combination now.
		expect(await keysOfPlayable("s-laugh")).toEqual([59]);
		expect(await keysOfPlayable("s-applause")).toEqual([59]);
	});

	test("\"Cancel\" gives the field what it held, and the first Escape answers the dialog alone", async () => {
		await openSoundEditor("Laugh");
		const recorder = one<KeyRecorder>(`${soundEditor} ms-keyrecorder`);
		await record(recorder, [60]);
		expect(dialog().textContent).toContain("Drum roll");

		await escapeDialog();
		// The field holds what it held when the recording began, and the editor is still open:
		// Escape went to the dialog, not to it.
		expect(recorder.keys).toEqual([59]);
		expect(one(soundEditor)).toBeDefined();
		await dialogGone();

		await closeEditor(soundEditor);
		// Nothing was saved.
		expect(await keysOfPlayable("s-drum")).toEqual([60]);
		expect(await keysOfPlayable("s-laugh")).toEqual([59]);
	});

	test("\"Reassign\" waits for the save: a cancelled form leaves the binding, a saved one clears it", async () => {
		// While the form is open, the plan is only a plan.
		await openSoundEditor("Laugh");
		await record(one<KeyRecorder>(`${soundEditor} ms-keyrecorder`), [60]);
		await choose("Reassign");
		expect(await keysOfPlayable("s-drum")).toEqual([60]);

		await closeEditor(soundEditor);
		// The form did not save: the binding keeps its keys.
		expect(await keysOfPlayable("s-drum")).toEqual([60]);

		await openSoundEditor("Laugh");
		await record(one<KeyRecorder>(`${soundEditor} ms-keyrecorder`), [60]);
		await choose("Reassign");
		click(byText<HTMLButtonElement>("button", "Save", one(soundEditor)));
		await gone(soundEditor);
		expect(await keysOfPlayable("s-drum")).toEqual([]);
		expect(await keysOfPlayable("s-laugh")).toEqual([60]);
	});

	test("the quick actions count in, and are said to sit in the settings", async () => {
		await openSoundEditor("Laugh");
		await record(one<KeyRecorder>(`${soundEditor} ms-keyrecorder`), [29, 57]);

		const text = dialog().textContent ?? "";
		expect(text).toContain("Stop all sounds");
		expect(text).toContain("Settings");

		await choose("Keep both");
		click(byText<HTMLButtonElement>("button", "Save", one(soundEditor)));
		await gone(soundEditor);
		// Both keep what they have.
		expect((await window.actions.getSettings()).quickActionKeys.stopSounds).toEqual([29, 57]);
		expect(await keysOfPlayable("s-laugh")).toEqual([29, 57]);
	});
});

describe("the editor of a group", () => {
	test("a recording over a taken combination asks, and a form closed without saving changes nothing", async () => {
		const editor = new GroupModal();
		void editor.openForEdit("g-reactions");
		await settle();
		await record(one<KeyRecorder>(`${groupEditor} ms-keyrecorder`), [59]);

		expect(dialog().textContent).toContain("Applause");

		await choose("Keep both");
		await closeEditor(groupEditor);
		expect(await keysOfPlayable("g-reactions")).toEqual([]);
	});
});

describe("the editor of a soundboard", () => {
	const openSoundboardEditor = async (name: string): Promise<void> => {
		byText<HTMLElement>("ms-soundboardlist ms-soundboard .title", name)
			.closest("ms-soundboard")!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
		await settle();
		expect(one(soundboardEditor)).toBeDefined();
	};

	test("a recording over a sound of another soundboard asks, and \"Cancel\" gives the field what it held", async () => {
		await openSoundboardEditor("Field");
		const recorder = one<KeyRecorder>(`${soundboardEditor} ms-keyrecorder`);
		await record(recorder, [87]);

		// "reaction_01" of the soundboard "Default", reached inside its group.
		const text = dialog().textContent ?? "";
		expect(text).toContain("reaction_01");
		expect(text).toContain("Default");

		await escapeDialog();
		// The field holds what the soundboard was opened with.
		expect(recorder.keys).toEqual([88]);
		await dialogGone();

		await closeEditor(soundboardEditor);
		expect(await keysOfPlayable("r1")).toEqual([87]);
	});

	test("\"Reassign\" clears the sound only once the soundboard is saved", async () => {
		await openSoundboardEditor("Field");
		await record(one<KeyRecorder>(`${soundboardEditor} ms-keyrecorder`), [87]);
		await choose("Reassign");

		// Not saved yet, nothing cleared.
		expect(await keysOfPlayable("r1")).toEqual([87]);

		click(byText<HTMLButtonElement>("button", "Save", one(soundboardEditor)));
		await gone(soundboardEditor);
		expect(await keysOfPlayable("r1")).toEqual([]);
		expect((await window.actions.getSoundboard("board-field")).soundboard.keys).toEqual([87]);
	});
});

describe("the settings form", () => {
	test("\"Reassign\" saves the combination at once, and clears the sound once that save went through", async () => {
		await openSettings();
		const stopSounds = quickRecorder(0);
		expect(stopSounds.keys).toEqual([29, 57]);
		await record(stopSounds, [59]);

		const text = dialog().textContent ?? "";
		expect(text).toContain("Applause");
		expect(text).toContain("Default");

		// The write the answer asks for is held on its way: nothing outside the settings is
		// touched before it went through.
		const holders = holdSaves();
		await choose("Reassign");
		expect(stopSounds.keys).toEqual([59]);
		expect(holders).toHaveLength(1);
		expect(await keysOfPlayable("s-applause")).toEqual([59]);

		// Gone through: the action has the combination, and the sound gives its keys up.
		holders[0]!();
		await settle();
		expect((await window.actions.getSettings()).quickActionKeys.stopSounds).toEqual([59]);
		expect(await keysOfPlayable("s-applause")).toEqual([]);
		vi.restoreAllMocks();
		await closeSettings();
	});

	test("a refused save clears nothing outside the settings, and gives the field what it held", async () => {
		await openSettings();
		// "Stop all sounds" holds F1 now, as the test before saved it; the soundboard "Field"
		// holds F11, as its editor saved before, and keeps it.
		const stopSounds = quickRecorder(0);
		expect(stopSounds.keys).toEqual([59]);
		app.failNext("saveSettings", { code: "settings.saveFailed", message: "Settings.json is locked by another process", retryable: true });
		await record(stopSounds, [87]);
		expect(dialog().textContent).toContain("Field");
		await choose("Reassign");
		await settle();

		// Said, and nothing saved: the field is what it held, the settings as they were, and
		// the soundboard keeps its keys.
		const message = all("ms-messagemodal").at(-1)!;
		expect(textOf(".modal-body p", message)).toBe("The settings could not be saved.");
		expect(stopSounds.keys).toEqual([59]);
		expect((await window.actions.getSettings()).quickActionKeys.stopSounds).toEqual([59]);
		expect((await window.actions.getSoundboard("board-field")).soundboard.keys).toEqual([87]);
		click(byText("button", "OK", message));
		await settle();
		await closeSettings();
	});

	test("a change of the form that is not saved yet counts in: an action cleared here is no conflict any more", async () => {
		await openSettings();
		// Cleared here, while the write of it is held: only the form knows — the backend still
		// has the combination on "Stop all sounds".
		const holders = holdSaves();
		click(clearOf(quickRecorder(0)));
		expect(quickRecorder(0).keys).toEqual([]);
		expect(holders).toHaveLength(1);
		await record(quickRecorder(1), [59]);
		// The form is what the field is asked against, and the form has the action cleared.
		expect(document.querySelector("ms-hotkeyconflictmodal")).toBeNull();
		holders[0]!();
		await settle();
		expect((await window.actions.getSettings()).quickActionKeys).toEqual({ playRandomSound: [59] });
		vi.restoreAllMocks();
		await closeSettings();
	});

	test("\"Reassign\" clears the sound once the combination is the action's as saved, though its write waited behind another and changed before it went out", async () => {
		// "Laugh" and "Keybinds" hold one combination between them.
		await window.actions.saveSettings({
			quickActionKeys: { ...app.savedSettings().quickActionKeys, toggleKeybinds: [29, 57] },
		});
		await openSettings();
		// A write of another field is on its way: what the answer below asks for waits behind it.
		// The launch with Windows is off until now, and is switched on — it is the first
		// togglable field of the form.
		const holders = holdSaves();
		click(all(`${settingsForm} ms-toggler`)[0]!);
		expect(holders).toHaveLength(1);
		await record(quickRecorder(0), [29, 57]);
		const text = dialog().textContent ?? "";
		expect(text).toContain("Laugh");
		expect(text).toContain("Keybinds");
		await choose("Reassign");
		// Asked for, not written yet: nothing gives its binding up.
		expect(quickRecorder(0).keys).toEqual([29, 57]);
		expect(await keysOfPlayable("s-laugh")).toEqual([29, 57]);

		// "Keybinds", to be cleared by the same write, gets another combination before that
		// write goes out.
		await record(quickRecorder(2), [92]);
		expect(quickRecorder(2).keys).toEqual([92]);
		expect(await keysOfPlayable("s-laugh")).toEqual([29, 57]);

		// Gone through: "Stop all sounds" has the combination, "Keybinds" its new one, and
		// "Laugh" gives its keys up.
		holders[0]!();
		await settle();
		expect((await window.actions.getSettings()).quickActionKeys)
			.toEqual({ playRandomSound: [59], stopSounds: [29, 57], toggleKeybinds: [92] });
		expect(await keysOfPlayable("s-laugh")).toEqual([]);

		// For the tests that follow: the two actions unbound again.
		click(clearOf(quickRecorder(0)));
		click(clearOf(quickRecorder(2)));
		await settle();
		expect((await window.actions.getSettings()).quickActionKeys).toEqual({ playRandomSound: [59] });
		vi.restoreAllMocks();
		await closeSettings();
	});

	test("Escape answers the conflict dialog alone, and \"Cancel\" gives the field what it held", async () => {
		await openSettings();
		const toggleKeybinds = quickRecorder(2);
		await record(toggleKeybinds, [59]);

		// "Play random sound" holds the combination, as the test before saved it.
		const text = dialog().textContent ?? "";
		expect(text).toContain("Play random sound");
		expect(text).toContain("Settings");

		await escapeDialog();
		// The field is what it was, and the form is still open.
		expect(toggleKeybinds.keys).toEqual([]);
		expect(isOpenSettings()).toBe(true);
		await dialogGone();
		await closeSettings();
	});
});

test("a sound can be rebound from webview keys when the hook is unavailable", async () => {
	app.setHookAvailable(false);
	try {
		await openSoundEditor("Laugh");
		const field = one<KeyRecorder>(soundEditor + " ms-keyrecorder");
		click(one(".keyrecorder-indicator", field));
		await settle();
		const key = (type: string, code: string) =>
			document.dispatchEvent(new KeyboardEvent(type, { code, bubbles: true, cancelable: true }));
		expect(key("keydown", "ControlLeft")).toBe(false);
		key("keydown", "F5");
		expect(all(".key", field).map(k => k.textContent)).toEqual(["Ctrl", "F5"]);
		key("keyup", "F5");
		expect(field.isRecording).toBe(true);
		key("keyup", "ControlLeft");
		await settle();
		expect(field.isRecording).toBe(false);
		click(byText<HTMLButtonElement>("button", "Save", one(soundEditor)));
		await gone(soundEditor);
		expect(await keysOfPlayable("s-laugh")).toEqual([29, 63]);
	} finally {
		app.setHookAvailable(true);
	}
});
