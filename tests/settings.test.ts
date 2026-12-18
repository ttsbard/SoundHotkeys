/**
 * The settings on their own tab: opened by the command under the list of groups, in place of
 * the soundboard; filled with what is saved; and saved from the change itself, field by field
 * (`docs/roadmaps/06-settings-gemini.md`, task 1).
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import {
	all, byText, choose, click, dragSlider, holdSaves, mountApp, nth, one, raise, settingsButton, settle, textOf,
	type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

/** Whatever a test before left holding the answers of a command. */
beforeEach(() => {
	vi.restoreAllMocks();
});

beforeAll(async () => {
	app = await mountApp({
		settings: {
			minimizeToTaskbar: true,
			processKeysOnRelease: false,
			pttKeys: [29, 47],
			quickActionKeys: { stopSounds: [42, 44] },
			soundsLocation: "C:\\SoundHotkeys\\Sounds",
			mainDevice: "Speakers",
			mainDeviceVolume: 0.8,
		},
	});
});

afterAll(async () => {
	await app.stop();
});

const form = "ms-settings";
const isOpen = (): boolean => one("#panel-right").classList.contains("settings-open");
const sliders = (): Element[] => all(`${form} ms-slider`);
const togglers = (): Element[] => all(`${form} ms-toggler`);
const recorders = (): Element[] => all(`${form} ms-keyrecorder`);
const selected = (dropdown: Element): string => dropdown.querySelector(".dropdown-text")?.textContent ?? "";
const options = (dropdown: Element): Array<string | undefined> => all("ms-dropdownitem", dropdown).map(item => item.textContent);
const sliderValue = (slider: Element): number => Number(one<HTMLInputElement>("input", slider).value);
const isOn = (toggler: Element): boolean => toggler.querySelector(".toggler-box")?.classList.contains("toggled") ?? false;
const isDisabled = (toggler: Element): boolean => toggler.classList.contains("disabled");
const keysOf = (recorder: Element): Array<string | undefined> => all(".key", recorder).map(key => key.textContent);
const locationInput = (): HTMLInputElement => one<HTMLInputElement>(`${form} ms-fileselector input`);
const openSettings = async (): Promise<void> => {
	click(one(settingsButton));
	await settle();
};
const back = async (): Promise<void> => {
	click(one(`${form} .settings-back`));
	await settle();
};
const escape = (): void => { document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true })); };
/** Types into a field: the value changes while the field still has the focus. */
const type = (input: HTMLInputElement, value: string): void => {
	input.value = value;
	input.dispatchEvent(new Event("input", { bubbles: true }));
};
/** Lets the field go, or enters into it: the browser fires `change` for a value the user changed. */
const enter = (input: HTMLInputElement): void => { input.dispatchEvent(new Event("change", { bubbles: true })); };
/** Moves a slider without letting it go: the value is heard, not saved. */
const move = (slider: Element, value: number): void => { type(one<HTMLInputElement>("input", slider), String(value)); };
/** The dialog the form opened last: an older one may still be going away. */
const lastDialog = (): HTMLElement => all<HTMLElement>("ms-messagemodal").at(-1)!;
/** The question about a taken combination that was asked last: an older one may still be
 * going away. */
const lastConflict = (): HTMLElement => all<HTMLElement>("ms-hotkeyconflictmodal").at(-1)!;
const dismiss = async (): Promise<void> => {
	click(all<HTMLButtonElement>("button", lastDialog()).at(-1)!);
	await settle();
};
/** Every patch the form and the tests saved, in order. */
const patches = (): Array<Record<string, unknown>> => app.callsTo("saveSettings").map(call => call[0] as Record<string, unknown>);

describe("the settings tab", () => {
	test("is opened by the command under the list of groups, in place of the soundboard", async () => {
		expect(isOpen()).toBe(false);
		// A popup of the action panel is closed on the way.
		click(one("#btnquicksettings"));
		expect(one("#quicksettings").classList.contains("closed")).toBe(false);
		await openSettings();
		expect(isOpen()).toBe(true);
		expect(one("#quicksettings").classList.contains("closed")).toBe(true);
		expect(textOf(`${form} .settings-header h1`)).toBe("Settings");
		expect(textOf(`${form} .settings-back span`)).toBe("Back to the soundboard");
	expect(all(`${form} .settings-section-title`).map(title => title.textContent))
		.toEqual(["Language and theme", "Audio Devices", "Hotkeys", "Startup and window behavior", "Sound location", "Zoom factor", "Updates"]);
		// There is nothing to save with: every change saves itself, and the form has no footer.
		expect(document.querySelector(`${form} .settings-footer`)).toBeNull();
		expect(all("button", one(form)).map(button => button.textContent)).not.toContain("Save");
		// Nothing was asked of the backend to show it, other than the devices as they are now.
		expect(app.callsTo("getAudioDevices")).toHaveLength(1);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
	});

	test("shows what is saved", () => {
		// Both languages, each in its own words, in the same order every time.
		expect(options(nth(`${form} ms-dropdown`, 0))).toEqual(["English", "Русский"]);
		expect(selected(nth(`${form} ms-dropdown`, 0))).toBe("English");
		// The two themes, dark until the profile says light.
		expect(options(nth(`${form} ms-dropdown`, 1))).toEqual(["Dark", "Light"]);
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Dark");
		// Device names are the system's own; "Default" and "None" are the interface's.
		expect(selected(nth(`${form} ms-dropdown`, 2))).toBe("Speakers");
		expect(options(nth(`${form} ms-dropdown`, 2))).toEqual(["Default", "Speakers", "Headphones", "CABLE Input"]);
		expect(selected(nth(`${form} ms-dropdown`, 3))).toBe("None");
		expect(options(nth(`${form} ms-dropdown`, 3))).toEqual(["None", "Default", "Speakers", "Headphones", "CABLE Input"]);
		// What starting with Windows is, and what the two buttons of the title bar do: two
		// flags of the starting, and a list each of the buttons. Starting with Windows is off,
		// and so is a start minimized with it.
		expect(all(`${form} ms-dropdown`)).toHaveLength(7);
		expect(selected(nth(`${form} ms-dropdown`, 4))).toBe("On the taskbar");
		expect(options(nth(`${form} ms-dropdown`, 4))).toEqual(["On the taskbar", "Hide in the tray"]);
		expect(selected(nth(`${form} ms-dropdown`, 5))).toBe("Hide in the tray");
		expect(options(nth(`${form} ms-dropdown`, 5))).toEqual(["Hide in the tray", "Quit"]);
		expect(togglers().map(isOn)).toEqual([false, false, false, true, false]);
		expect(all(`${form} .toggler-label`, one(form)).map(label => label.textContent)).toEqual([
			"Run at Windows sign-in",
			"Start minimized to the tray",
			"Process keybinds only on key release",
			"Check at startup",
			"Check periodically",
		]);
		expect(sliders().map(sliderValue)).toEqual([0.8, 1, 1]);
		// One whole phrase per hotkey: nothing is combined with a translated prefix.
		expect(all(`${form} .modal-label`).map(label => label.textContent)).toEqual([
			"Language", "Theme",
			"Main device", "Main device volume", "Secondary device", "Secondary device volume",
			"Stop all sounds", "Play random sound", "Toggle keybinds", "Toggle sound overlap", "Toggle sound looping",
			"PTT keys to press",
			"When minimized", "When the close button is clicked",
			"Check interval",
		]);
		expect(recorders().map(keysOf)).toEqual([["Shift", "Z"], [], [], [], [], ["Ctrl", "V"]]);
		expect(locationInput().value).toBe("C:\\SoundHotkeys\\Sounds");
		// Under the list of the ×, what hiding in the tray means. The hint of the zoom carries
		// its keys as elements, never as markup of the message. The interval of the periodic
		// update check says what it is for, under its list.
		const hints = all(`${form} .settings-hint`);
		expect(hints).toHaveLength(3);
		expect(hints[0]!.textContent).toBe("While hidden in the tray, SoundHotkeys keeps running in the background: the hotkeys and the sounds keep working. To quit completely, use the tray menu, Alt+F4 or the close of the system.");
		expect(hints[1]!.textContent).toBe("Use Ctrl + / − to zoom in or out. Ctrl 0 to reset the zoom.");
		expect(all("kbd", hints[1]!).map(cap => cap.textContent)).toEqual(["Ctrl", "+", "−", "Ctrl", "0"]);
		expect(hints[2]!.textContent).toBe("How often to look for a new version while the periodic check is on. The interval is kept while the check is off.");
		// Filling the form is no change: nothing was written for any of it.
		expect(app.callsTo("saveSettings")).toHaveLength(0);
	});

	test("is left from Back and from Escape with nothing undone, but not while a hotkey is recorded", async () => {
		// A hotkey is being recorded: the keys the backend hears are what the recorder shows.
		click(nth(`${form} ms-keyrecorder`, 0));
		await settle();
		expect(nth(`${form} ms-keyrecorder`, 0).classList.contains("recording")).toBe(true);
		app.pressKeys([29, 45]);
		expect(keysOf(nth(`${form} ms-keyrecorder`, 0))).toEqual(["Ctrl", "X"]);
		// The first Escape cancels the recording alone; the form stays, and nothing is saved
		// of what it heard.
		document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
		app.escapeKeys();
		escape();
		expect(isOpen()).toBe(true);
		expect(nth(`${form} ms-keyrecorder`, 0).classList.contains("recording")).toBe(false);
		expect(keysOf(nth(`${form} ms-keyrecorder`, 0))).toEqual(["Shift", "Z"]);
		expect(app.callsTo("saveSettings")).toHaveLength(0);

		escape();
		expect(isOpen()).toBe(false);
		expect(app.callsTo("saveSettings")).toHaveLength(0);

		// A recording still running when the form goes away is stopped.
		await openSettings();
		click(nth(`${form} ms-keyrecorder`, 1));
		await settle();
		await back();
		expect(isOpen()).toBe(false);
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(1);
		expect(nth(`${form} ms-keyrecorder`, 1).classList.contains("recording")).toBe(false);
	});

	test("saves each field as it changes, and that field alone: Back undoes nothing", async () => {
		app.clearHistory();
		await openSettings();
		choose(nth(`${form} ms-dropdown`, 0), "Русский");
		await settle();
		// The language of the document and of the command that opened the form, once the
		// backend confirmed the save.
		expect(document.documentElement.lang).toBe("ru");
		expect(textOf(`${settingsButton} span`)).toBe("Настройки");

		// The theme is shown from the pick on, and saved with it.
		choose(nth(`${form} ms-dropdown`, 1), "Светлая");
		await settle();
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		// Device names are the system's own, whatever the language of the interface.
		choose(nth(`${form} ms-dropdown`, 2), "Headphones");
		choose(nth(`${form} ms-dropdown`, 3), "CABLE Input");
		await settle();
		// The "−" goes to the tray instead of the taskbar, and the × ends the application. The
		// flag of a minimized start cannot be set while starting with Windows is off: a click
		// on it writes nothing. Then the rest.
		choose(nth(`${form} ms-dropdown`, 4), "Скрыть в трей");
		await settle();
		click(nth(`${form} ms-toggler`, 1));
		click(nth(`${form} ms-toggler`, 2));
		await settle();
		choose(nth(`${form} ms-dropdown`, 5), "Завершить работу");
		await settle();

		// One write per change, each carrying its field and nothing else — not the devices
		// through the commands of the popup, nor the rest of the form.
		expect(patches()).toEqual([
			{ locale: "ru" },
			{ theme: "light" },
			{ mainDevice: "Headphones" },
			{ secondaryDevice: "CABLE Input" },
			{ minimizeToTaskbar: false },
			{ processKeysOnRelease: true },
			{ closeAction: "exit" },
		]);
		expect(app.callsTo("setMainDevice")).toHaveLength(0);
		expect(app.callsTo("setSecondaryDevice")).toHaveLength(0);

		// Left: everything stays as it was changed.
		await back();
		expect(isOpen()).toBe(false);
		expect(app.savedSettings()).toMatchObject({
			locale: "ru", theme: "light", mainDevice: "Headphones", secondaryDevice: "CABLE Input",
			closeAction: "exit", minimizeToTaskbar: false, processKeysOnRelease: true,
		});
		expect(document.documentElement.lang).toBe("ru");
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		expect(textOf(`${settingsButton} span`)).toBe("Настройки");

		// Opened again, the form shows what is saved: the "−" to the tray, the × the end, and
		// the flag of a minimized start not to be set while starting with Windows is off.
		await openSettings();
		expect(selected(nth(`${form} ms-dropdown`, 0))).toBe("Русский");
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Светлая");
		expect(selected(nth(`${form} ms-dropdown`, 2))).toBe("Headphones");
		expect(selected(nth(`${form} ms-dropdown`, 3))).toBe("CABLE Input");
		expect(selected(nth(`${form} ms-dropdown`, 4))).toBe("Скрыть в трей");
		expect(selected(nth(`${form} ms-dropdown`, 5))).toBe("Завершить работу");
		expect(togglers().map(isOn)).toEqual([false, false, true, true, false]);
		expect(isDisabled(nth(`${form} ms-toggler`, 1))).toBe(true);
		expect(app.callsTo("saveSettings")).toHaveLength(7);
	});

	test("changes the volume while the slider moves and saves it when the move is over, the steps of the keyboard included", async () => {
		app.clearHistory();
		const main = nth(`${form} ms-slider`, 0);
		// While the slider is held it is heard, and nothing is written for it.
		move(main, 0.25);
		expect(app.callsTo("setDeviceVolumeLive")).toEqual([["main", 0.25]]);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		// Let go of: saved.
		enter(one<HTMLInputElement>("input", main));
		await settle();
		expect(patches()).toEqual([{ mainDeviceVolume: 0.25 }]);
		expect(app.savedSettings().mainDeviceVolume).toBe(0.25);

		// A key of the keyboard moves the slider and ends the move with each step: saved the
		// same way, without a pointer.
		dragSlider(nth(`${form} ms-slider`, 1), 0.4);
		await settle();
		expect(patches()).toEqual([{ mainDeviceVolume: 0.25 }, { secondaryDeviceVolume: 0.4 }]);
		expect(app.callsTo("setDeviceVolumeLive")).toEqual([["main", 0.25], ["secondary", 0.4]]);

		// What was saved is what the form shows when it comes back.
		await back();
		await openSettings();
		expect(sliders().map(sliderValue)).toEqual([0.25, 0.4, 1]);
	});

	test("takes the location in only when its editing is over, and never writes the default shown for an empty setting", async () => {
		app.clearHistory();
		const input = locationInput();
		// Typed into, the field saves nothing per character.
		type(input, "D:/Other");
		expect(app.callsTo("parsePath")).toHaveLength(0);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		// Entered: checked, saved as the path the backend reads from it, and shown as that.
		enter(input);
		await settle();
		expect(app.callsTo("parsePath")).toEqual([["D:/Other"]]);
		expect(patches()).toEqual([{ soundsLocation: "D:\\Other" }]);
		expect(input.value).toBe("D:\\Other");

		// An empty setting shows the default location. The field is let go of as it is: the
		// default is not written in place of the empty value.
		window.actions.saveSettings({ soundsLocation: "" });
		await settle();
		expect(input.value).toBe(app.defaultMovePath);
		app.clearHistory();
		enter(input);
		await settle();
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		// Nor when another field is saved: the patch carries that field alone.
		choose(nth(`${form} ms-dropdown`, 0), "English");
		await settle();
		expect(patches()).toEqual([{ locale: "en" }]);
		expect(app.savedSettings().soundsLocation).toBe("");
		expect(input.value).toBe(app.defaultMovePath);

		// A folder picked in the dialog of the system is taken in as entered.
		app.clearHistory();
		app.nextBrowsedFolder = "E:\\Picked";
		click(one<HTMLButtonElement>(".fileselector-button", one(form)));
		await settle();
		expect(patches()).toEqual([{ soundsLocation: "E:\\Picked" }]);
		expect(input.value).toBe("E:\\Picked");

		// Left while the field still holds a path that was being typed: it is taken in as a
		// field let go of is.
		app.clearHistory();
		type(input, "F:\\Typed");
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		await back();
		expect(isOpen()).toBe(false);
		expect(patches()).toEqual([{ soundsLocation: "F:\\Typed" }]);
		expect(app.savedSettings().soundsLocation).toBe("F:\\Typed");
	});

	test("refuses a location that is not one, says so, and does not keep the language from being changed", async () => {
		app.clearHistory();
		await openSettings();
		const input = locationInput();
		type(input, "Sounds");
		enter(input);
		await settle();
		// Nothing is written; the field goes back to what is saved, and says what is wrong.
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		expect(input.value).toBe("F:\\Typed");
		expect(input.classList.contains("warn")).toBe(true);
		const dialog = lastDialog();
		expect(textOf("h1", dialog)).toBe("Settings");
		expect(textOf(".modal-body p", dialog)).toBe("Enter the path of a folder, for example C:\\SoundHotkeys\\Sounds.");
		// The first Escape answers the dialog alone; the form stays for the next one.
		escape();
		await settle();
		expect(isOpen()).toBe(true);
		expect(app.callsTo("parsePath")).toEqual([["Sounds"]]);

		// The error of the path is the path's: a language picked right after is saved.
		choose(nth(`${form} ms-dropdown`, 0), "Русский");
		await settle();
		expect(patches()).toEqual([{ locale: "ru" }]);
		expect(app.savedSettings()).toMatchObject({ locale: "ru", soundsLocation: "F:\\Typed" });
		expect(textOf(`${form} .settings-back span`)).toBe("Назад к панели");
		escape();
		expect(isOpen()).toBe(false);
		expect(app.callsTo("saveSettings")).toHaveLength(1);
	});

	test("says a refused save, puts the field back unless it changed again, and lets the next change through", async () => {
		app.clearHistory();
		await openSettings();
		// The launch with Windows, whose save writes the registry: what the backend refuses
		// for, the form puts back.
		const toggler = nth(`${form} ms-toggler`, 0);
		expect(isOn(toggler)).toBe(false);
		app.failNext("saveSettings", { code: "settings.saveFailed", message: "Windows autostart could not be changed: access is denied", retryable: true });
		click(toggler);
		await settle();

		// The field is what is saved, and the error is said in the language still shown,
		// without the text of the backend.
		expect(isOn(toggler)).toBe(false);
		expect(app.savedSettings().startOnWindowsLogin).toBe(false);
		expect(isOpen()).toBe(true);
		const dialog = lastDialog();
		expect(textOf("h1", dialog)).toBe("Настройки");
		expect(textOf(".modal-body p", dialog)).toBe("Не удалось сохранить настройки.");
		expect(textOf(".modal-body p", dialog)).not.toContain("access is denied");
		// The first Escape is the dialog's alone.
		escape();
		await settle();
		expect(isOpen()).toBe(true);

		// The next change goes through.
		app.clearHistory();
		click(toggler);
		await settle();
		expect(isOn(toggler)).toBe(true);
		expect(patches()).toEqual([{ startOnWindowsLogin: true }]);
		expect(app.savedSettings().startOnWindowsLogin).toBe(true);
		// The flag of a minimized start can be set while the launch with Windows is on.
		expect(isDisabled(nth(`${form} ms-toggler`, 1))).toBe(false);

		// Changed again while its write was on its way: the refusal of that write does not put
		// the field back — the newer change is on its way, and is what gets saved.
		const holders = holdSaves();
		app.clearHistory();
		app.failNext("saveSettings", { code: "settings.saveFailed", message: "Windows autostart could not be changed: access is denied", retryable: true });
		click(toggler);
		expect(holders).toHaveLength(1);
		expect(isOn(toggler)).toBe(false);
		expect(isDisabled(nth(`${form} ms-toggler`, 1))).toBe(true);
		click(toggler);
		expect(isOn(toggler)).toBe(true);
		expect(isDisabled(nth(`${form} ms-toggler`, 1))).toBe(false);
		holders[0]!();
		await settle();
		expect(isOn(toggler)).toBe(true);
		expect(app.savedSettings().startOnWindowsLogin).toBe(true);
		expect(textOf(".modal-body p", lastDialog())).toBe("Не удалось сохранить настройки.");
		expect(holders).toHaveLength(2);
		holders[1]!();
		await settle();
		// The refused write was asked for all the same; what reached the file is the newer change.
		expect(patches()).toEqual([{ startOnWindowsLogin: false }, { startOnWindowsLogin: true }]);
		expect(app.savedSettings().startOnWindowsLogin).toBe(true);
		vi.restoreAllMocks();
		await dismiss();
		await back();
	});

	test("keeps the last values when fields change faster than the backend answers, and goes on saving while the form is left", async () => {
		app.clearHistory();
		await openSettings();
		const holders = holdSaves();
		choose(nth(`${form} ms-dropdown`, 0), "English");
		// The first write is on its way; everything that changes now waits behind it. (The light
		// that is saved stays out of it: a field set to what it is saved as is no change.)
		choose(nth(`${form} ms-dropdown`, 1), "Тёмная");
		dragSlider(nth(`${form} ms-slider`, 0), 0.5);
		click(nth(`${form} ms-toggler`, 2));
		// A field that changes again is written once, with its last value.
		choose(nth(`${form} ms-dropdown`, 0), "Русский");
		await settle();
		expect(holders).toHaveLength(1);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		expect(app.savedSettings()).toMatchObject({ locale: "ru", theme: "light", mainDeviceVolume: 0.25 });

		// Left and opened again while the writes wait: the form shows what is to be saved.
		await back();
		await openSettings();
		expect(selected(nth(`${form} ms-dropdown`, 0))).toBe("Русский");
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Тёмная");
		expect(sliderValue(nth(`${form} ms-slider`, 0))).toBe(0.5);
		expect(isOn(nth(`${form} ms-toggler`, 2))).toBe(false);

		// The first write is answered: the waiting changes go out as one patch.
		holders[0]!();
		await settle();
		expect(patches()).toEqual([{ locale: "en" }]);
		expect(holders).toHaveLength(2);
		holders[1]!();
		await settle();
		expect(patches()).toEqual([
			{ locale: "en" },
			{ theme: "dark", mainDeviceVolume: 0.5, processKeysOnRelease: false, locale: "ru" },
		]);
		expect(app.savedSettings()).toMatchObject({ locale: "ru", theme: "dark", mainDeviceVolume: 0.5, processKeysOnRelease: false });
		// The form shows what was saved, and the window with it.
		expect(selected(nth(`${form} ms-dropdown`, 0))).toBe("Русский");
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Тёмная");
		expect(sliderValue(nth(`${form} ms-slider`, 0))).toBe(0.5);
		expect(isOn(nth(`${form} ms-toggler`, 2))).toBe(false);
		expect(document.documentElement.lang).toBe("ru");
		expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
		// What a window made again — from the tray, or after a start — starts from.
		expect((await app.getInitialContent()).settings).toMatchObject({
			locale: "ru", theme: "dark", mainDeviceVolume: 0.5, processKeysOnRelease: false,
		});
		vi.restoreAllMocks();
	});

	test("follows what changed elsewhere, field by field, but never over a change of its own that is not saved yet", async () => {
		app.clearHistory();
		// The tray menu, say, while the form is open.
		window.actions.saveSettings({
			mainDeviceVolume: 0.3,
			closeAction: "exit",
			pttKeys: [91],
			quickActionKeys: { ...app.savedSettings().quickActionKeys, playRandomSound: [60] },
			soundsLocation: "D:\\Elsewhere",
		});
		await settle();
		expect(sliderValue(nth(`${form} ms-slider`, 0))).toBe(0.3);
		// The × ends the application now; the "−" still shows what it is.
		expect(selected(nth(`${form} ms-dropdown`, 5))).toBe("Завершить работу");
		expect(keysOf(nth(`${form} ms-keyrecorder`, 5))).toEqual(["F13"]);
		expect(keysOf(nth(`${form} ms-keyrecorder`, 1))).toEqual(["F2"]);
		expect(locationInput().value).toBe("D:\\Elsewhere");
		window.actions.saveSettings({ theme: "light", closeAction: "tray", minimizeToTaskbar: false });
		await settle();
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Светлая");
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		expect(selected(nth(`${form} ms-dropdown`, 4))).toBe("Скрыть в трей");
		expect(selected(nth(`${form} ms-dropdown`, 5))).toBe("Скрыть в трей");
		// Following writes nothing.
		expect(patches()).toHaveLength(2);

		// A volume moved here while its write is on its way is the user's: a telling that
		// carries another volume does not move the slider back.
		const holders = holdSaves();
		dragSlider(nth(`${form} ms-slider`, 0), 0.6);
		expect(holders).toHaveLength(1);
		raise("settingsChanged", { ...app.savedSettings(), mainDeviceVolume: 0.1 });
		await settle();
		expect(sliderValue(nth(`${form} ms-slider`, 0))).toBe(0.6);
		holders[0]!();
		await settle();
		expect(sliderValue(nth(`${form} ms-slider`, 0))).toBe(0.6);
		expect(app.savedSettings().mainDeviceVolume).toBe(0.6);
		vi.restoreAllMocks();
		await back();
	});

	test("shows the theme from the pick on, keeps it through a telling from elsewhere while it is on its way, and leaves it on over Escape", async () => {
		app.clearHistory();
		await openSettings();
		// The dark from elsewhere, for the pick to be a change.
		window.actions.saveSettings({ theme: "dark" });
		await settle();
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Тёмная");
		app.clearHistory();
		const holders = holdSaves();
		choose(nth(`${form} ms-dropdown`, 1), "Светлая");
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		expect(app.savedSettings().theme).toBe("dark");
		expect(holders).toHaveLength(1);

		// The looping switched on elsewhere — a telling that carries the theme as it is saved
		// still: the pick stays on the window and in the list.
		window.actions.saveSettings({
			quickActionStates: { ...app.savedSettings().quickActionStates, toggleSoundLooping: true },
		});
		await settle();
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Светлая");
		holders[0]!();
		await settle();
		expect(app.savedSettings()).toMatchObject({ theme: "light" });
		// The looping off again, for the runs that follow.
		window.actions.saveSettings({
			quickActionStates: { ...app.savedSettings().quickActionStates, toggleSoundLooping: false },
		});
		vi.restoreAllMocks();
		await settle();

		// Saved as picked; nothing is undone on the way out.
		choose(nth(`${form} ms-dropdown`, 1), "Тёмная");
		await settle();
		expect(app.savedSettings().theme).toBe("dark");
		escape();
		expect(isOpen()).toBe(false);
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Тёмная");
		expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
	});

	test("saves the zoom as it changes, from the slider and from the shortcuts alike, and keeps it for a window made again", async () => {
		app.clearHistory();
		await openSettings();
		const zoom = nth(`${form} ms-slider`, 2);
		expect(sliderValue(zoom)).toBe(1);
		dragSlider(zoom, 1.5);
		await settle();
		expect(app.callsTo("zoomSet")).toEqual([[1.5]]);
		expect(patches()).toEqual([{ zoomFactor: 1.5 }]);
		expect(sliderValue(zoom)).toBe(1.5);
		// The shortcuts of the window go the same way, and are saved the same way: saved as
		// the slider steps, not with the arithmetic of the step left in.
		app.clearHistory();
		window.dispatchEvent(new KeyboardEvent("keyup", { key: "-", ctrlKey: true }));
		await settle();
		expect(app.callsTo("zoomIncrement")).toEqual([[-0.1]]);
		expect(patches()).toEqual([{ zoomFactor: 1.4 }]);
		expect(sliderValue(zoom)).toBeCloseTo(1.4);
		window.dispatchEvent(new KeyboardEvent("keyup", { key: "0", ctrlKey: true }));
		await settle();
		expect(patches()).toEqual([{ zoomFactor: 1.4 }, { zoomFactor: 1 }]);
		expect(sliderValue(zoom)).toBe(1);

		// Zoomed with the form closed, it is saved all the same; a window made again starts
		// from it.
		await back();
		app.clearHistory();
		window.dispatchEvent(new KeyboardEvent("keyup", { key: "+", ctrlKey: true }));
		await settle();
		expect(patches()).toEqual([{ zoomFactor: 1.1 }]);
		expect((await app.getInitialContent()).settings.zoomFactor).toBe(1.1);
		expect(await window.actions.zoomGet()).toBeCloseTo(1.1);
		// At 100% again, for the runs that follow.
		app.clearHistory();
		window.dispatchEvent(new KeyboardEvent("keyup", { key: "0", ctrlKey: true }));
		await settle();
		expect(patches()).toEqual([{ zoomFactor: 1 }]);
	});

	test("saves the push-to-talk keys as recorded and as cleared, and a quick action with the whole map of them", async () => {
		app.clearHistory();
		await openSettings();
		const ptt = nth(`${form} ms-keyrecorder`, 5);
		expect(keysOf(ptt)).toEqual(["F13"]);
		click(ptt);
		await settle();
		app.pressKeys([91, 107]);
		expect(keysOf(ptt)).toEqual(["F13", "F24"]);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		// Every key is back up: the recording is over, and saved.
		app.releaseKeys([91, 107]);
		await settle();
		expect(patches()).toEqual([{ pttKeys: [91, 107] }]);
		expect(app.savedSettings().pttKeys).toEqual([91, 107]);
		// Cleared: saved as no keys.
		app.clearHistory();
		click(one(".keyrecorder-clear", ptt));
		await settle();
		expect(patches()).toEqual([{ pttKeys: [] }]);
		expect(keysOf(ptt)).toEqual([]);

		// A quick action: the backend replaces the map whole, so the write carries every
		// action, the others as they are saved.
		app.clearHistory();
		click(nth(`${form} ms-keyrecorder`, 2));
		await settle();
		app.releaseKeys([61]);
		await settle();
		expect(patches()).toEqual([{
			quickActionKeys: { stopSounds: [42, 44], playRandomSound: [60], toggleKeybinds: [61] },
		}]);
		// Cleared: the action is left out of the map.
		app.clearHistory();
		click(one(".keyrecorder-clear", nth(`${form} ms-keyrecorder`, 0)));
		await settle();
		expect(patches()).toEqual([{ quickActionKeys: { playRandomSound: [60], toggleKeybinds: [61] } }]);
		expect(app.savedSettings().quickActionKeys).toEqual({ playRandomSound: [60], toggleKeybinds: [61] });
	});

	test("a quick action recorded over a taken combination is saved on Keep both, and not on Cancel", async () => {
		app.clearHistory();
		await openSettings();
		// The field of "Toggle sound overlap": free, and "Applause" holds what is about to be recorded.
		const overlap = nth(`${form} ms-keyrecorder`, 3);
		click(overlap);
		await settle();
		app.releaseKeys([59]);
		await settle();
		// "Applause" holds F1: the form asks what becomes of it.
		const dialog = lastConflict();
		expect(textOf(".hotkey-conflict-name", dialog)).toBe("Applause");
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		// Cancel: the field is what it held, and nothing is written.
		click(byText("button", "Отмена", dialog));
		await settle();
		expect(keysOf(overlap)).toEqual([]);
		expect(app.callsTo("saveSettings")).toHaveLength(0);

		// Recorded again, and kept both: the action takes the combination in, and Applause keeps it.
		app.clearHistory();
		click(overlap);
		await settle();
		app.releaseKeys([59]);
		await settle();
		// The dialog of the question before is still going away: the last one is this question's.
		const again = lastConflict();
		expect(again).not.toBe(dialog);
		click(byText("button", "Оставить оба", again));
		await settle();
		expect(patches()).toEqual([{
			quickActionKeys: { playRandomSound: [60], toggleKeybinds: [61], toggleSoundOverlap: [59] },
		}]);
		expect(keysOf(overlap)).toEqual(["F1"]);
		expect((await window.actions.getPlayable("s-applause"))!.data.keys).toEqual([59]);
		await back();
	});

	test("hands over what is not saved when the window is about to go away", async () => {
		app.clearHistory();
		await openSettings();
		// The launch with Windows, off whatever the tests before left it as: what follows is
		// two changes of one togglable field.
		window.actions.saveSettings({ startOnWindowsLogin: false });
		await settle();
		app.clearHistory();
		const holders = holdSaves();
		const toggler = nth(`${form} ms-toggler`, 0);
		expect(isOn(toggler)).toBe(false);
		// The first change is on its way, held; the second waits behind it.
		click(toggler);
		click(toggler);
		expect(holders).toHaveLength(1);
		// The shell asks the window to hand over what it holds, under a number.
		raise("flushRequested", 7);
		await settle();
		expect(app.callsTo("flushCompleted")).toHaveLength(0);
		// The first write answered: the second goes out, and the answer waits for it.
		holders[0]!();
		await settle();
		expect(holders).toHaveLength(2);
		expect(app.callsTo("flushCompleted")).toHaveLength(0);
		holders[1]!();
		await settle();
		expect(app.callsTo("flushCompleted")).toEqual([[7]]);
		expect(patches()).toEqual([{ startOnWindowsLogin: true }, { startOnWindowsLogin: false }]);
		expect(app.savedSettings().startOnWindowsLogin).toBe(false);
		// Nothing left to write: answered at once, under the number it was asked with.
		raise("flushRequested", 8);
		await settle();
		expect(app.callsTo("flushCompleted")).toEqual([[7], [8]]);
		vi.restoreAllMocks();
		await back();
	});
});
