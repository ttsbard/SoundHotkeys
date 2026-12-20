import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import KeyRecorder from "../src/renderer/elements/keyRecorder";
import { GroupModal } from "../src/renderer/modals";
import {
	all, byText, click, mountApp, one, settle, soundItem,
	type MockSeedSoundboard, type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

/** A library with one combination on several kinds of binding to run into: sounds, a sound in
 * a group, a soundboard of its own, and a quick action in the settings. */
const conflictSeed: MockSeedSoundboard[] = [
	{
		name: "Default", uuid: "board-default", children: [
			{ sound: "Applause", uuid: "s-applause", keys: [79] },
			{ sound: "Laugh", uuid: "s-laugh", keys: [91] },
			{ sound: "Drum roll", uuid: "s-drum", keys: [60] },
			{
				group: "Reactions", uuid: "g-reactions", mode: "sequence", children: [
					{ sound: "reaction_01", uuid: "r1", keys: [61007] },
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

async function record(recorder: KeyRecorder, code: string, ctrlKey = false): Promise<void> {
	await recorder.start();
	document.dispatchEvent(new KeyboardEvent("keydown", { code, ctrlKey, bubbles: true }));
	await settle();
}

const keysOfPlayable = async (uuid: string): Promise<number[]> => (await window.actions.getPlayable(uuid))!.data.keys;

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

describe("conflicting registrations", () => {
	test("a draft shortcut has no status caption and asks before discarding", async () => {
		await openSoundEditor("Laugh");
		const recorder = one<KeyRecorder>("ms-soundmodal ms-keyrecorder");
		await record(recorder, "F11", true);
		expect(recorder.keys).toEqual([29, 87]);
		expect(one<HTMLElement>(".keyrecorder-status", recorder).hidden).toBe(true);
		click(byText<HTMLButtonElement>("button", "Close", one(soundEditor)));
		await settle();
		const confirm = one("ms-confirmmodal");
		click(byText<HTMLButtonElement>("button", "Discard", one(".modal-footer", confirm)));
		await gone(soundEditor);
		expect(await keysOfPlayable("s-laugh")).toEqual([91]);
	});

	test("excludes the edited owner and keeps a free combination in the draft", async () => {
		await openSoundEditor("Applause");
		const recorder = one<KeyRecorder>(`${soundEditor} ms-keyrecorder`);
		await record(recorder, "Numpad1");
		expect(document.querySelector("ms-hotkeyconflictmodal")).toBeNull();
		expect(recorder.keys).toEqual([79]);
		await closeEditor(soundEditor);
	});

	test("shows the sound and its board with no transfer or duplicate option", async () => {
		await openSoundEditor("Laugh");
		const recorder = one<KeyRecorder>(`${soundEditor} ms-keyrecorder`);
		await record(recorder, "Numpad1");
		expect(dialog().textContent).toContain("Applause");
		expect(dialog().textContent).toContain("Default");
		expect(all(".modal-footer button", dialog())).toHaveLength(1);
		expect(recorder.keys).toEqual([91]);
		await choose("OK");
		await closeEditor(soundEditor);
		expect(await keysOfPlayable("s-applause")).toEqual([79]);
		expect(await keysOfPlayable("s-laugh")).toEqual([91]);
	});

	test("a group cannot take a command", async () => {
		void new GroupModal().openForEdit("g-reactions");
		await settle();
		const recorder = one<KeyRecorder>(`${groupEditor} ms-keyrecorder`);
		await record(recorder, "Space", true);
		expect(dialog().textContent).toContain("Settings");
		expect(recorder.keys).toEqual([]);
		await escapeDialog();
		await dialogGone();
		await closeEditor(groupEditor);
	});

	test("dedicated End conflicts with a nested legacy End", async () => {
		byText<HTMLElement>("ms-soundboardlist ms-soundboard .title", "Field")
			.closest("ms-soundboard")!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
		await settle();
		const recorder = one<KeyRecorder>(`${soundboardEditor} ms-keyrecorder`);
		await record(recorder, "End");
		expect(dialog().textContent).toContain("reaction_01");
		expect(recorder.keys).toEqual([88]);
		await choose("OK");
		await closeEditor(soundboardEditor);
		expect(await keysOfPlayable("r1")).toEqual([61007]);
	});

	test("a command cannot displace a sound, even on Escape", async () => {
		await openSettings();
		app.clearHistory();
		await record(quickRecorder(0), "Numpad1");
		expect(dialog().textContent).toContain("Applause");
		await escapeDialog();
		await dialogGone();
		expect(isOpenSettings()).toBe(true);
		expect(quickRecorder(0).keys).toEqual([29, 57]);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		expect(app.callsTo("editPlayable")).toHaveLength(0);
		await closeSettings();
	});

	test("shows the legacy End warning but no F12 caption without rewriting the profile", async () => {
		await openSettings();
		const recorder = quickRecorder(0);
		app.clearHistory();
		recorder.keys = [61007];
		await settle();
		expect(recorder.textContent).toContain("This is End");
		recorder.keys = [29, 88];
		await settle();
		expect(recorder.textContent).not.toContain("debugging");
		recorder.keys = [79];
		await settle();
		expect(recorder.textContent).toContain("other apps");
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		await closeSettings();
	});

	test("only the enable shortcut remains reserved while shortcuts are off", async () => {
		const saved = app.savedSettings();
		vi.spyOn(window.actions, "getSettings").mockResolvedValue({
			...saved, quickActionStates: { toggleKeybinds: false },
			quickActionKeys: { stopSounds: [29, 57], toggleKeybinds: [29, 37] },
		});
		await openSettings();
		quickRecorder(2).keys = [29, 37];
		await settle();
		expect(quickRecorder(0).textContent).toContain("Disabled");
		expect(quickRecorder(2).textContent).toContain("Active");
		await closeSettings();
	});

	test("an unavailable command can retry without changing the saved keys", async () => {
		const read = vi.spyOn(window.actions, "getUnavailableHotkeys").mockResolvedValue([[3613, 57]]);
		const retry = vi.spyOn(window.actions, "retryHotkeys").mockImplementation(async () => {
			read.mockResolvedValue([]);
			return [];
		});
		await openSettings();
		const field = quickRecorder(0);
		const button = one<HTMLButtonElement>(".keyrecorder-retry", field);
		expect(button.hidden).toBe(false);
		expect(field.textContent).toContain("Unavailable");
		click(button);
		await settle();
		expect(retry).toHaveBeenCalledOnce();
		expect(field.isRecording).toBe(false);
		expect(button.hidden).toBe(true);
		expect(field.textContent).toContain("Active");
		expect(field.keys).toEqual([29, 57]);
		await closeSettings();
	});
});
