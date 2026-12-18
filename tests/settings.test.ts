/**
 * The settings on their own tab: opened by the command under the list of groups, in place of
 * the soundboard; filled with what is saved; a draft until "Save"
 * (`05-frontend-ui.md`, `004-localization.md` §3 of the fork).
 */

import { afterAll, beforeAll, describe, expect, test } from "vitest";
import {
	all, byText, choose, click, dragSlider, mountApp, nth, one, raise, settingsButton, settle, textOf,
	type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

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
const keysOf = (recorder: Element): Array<string | undefined> => all(".key", recorder).map(key => key.textContent);
const footerButton = (label: string): HTMLElement => byText<HTMLElement>(`${form} .settings-footer button`, label);
const openSettings = async (): Promise<void> => {
	click(one(settingsButton));
	await settle();
};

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
			.toEqual(["Language and theme", "Audio Devices", "Hotkeys", "Behavior", "Sound location", "Zoom factor"]);
		expect(all(`${form} .settings-footer button`).map(button => button.textContent)).toEqual(["Close", "Save"]);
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
		// What a close of the window does, in the language of the interface.
		expect(selected(nth(`${form} ms-dropdown`, 4))).toBe("Minimize to the tray");
		expect(options(nth(`${form} ms-dropdown`, 4))).toEqual(["Minimize to the tray", "Minimize to the taskbar", "Quit"]);
		expect(sliders().map(sliderValue)).toEqual([0.8, 1, 1]);
		expect(togglers().map(isOn)).toEqual([true, false]);
		// One whole phrase per hotkey: nothing is combined with a translated prefix.
		expect(all(`${form} .modal-label`).map(label => label.textContent)).toEqual([
			"Language", "Theme",
			"Main device", "Main device volume", "Secondary device", "Secondary device volume",
			"Stop all sounds", "Play random sound", "Toggle keybinds", "Toggle sound overlap", "Toggle sound looping",
			"PTT keys to press", "When the window is closed",
		]);
		expect(recorders().map(keysOf)).toEqual([["Shift", "Z"], [], [], [], [], ["Ctrl", "V"]]);
		expect(one<HTMLInputElement>(`${form} ms-fileselector input`).value).toBe("C:\\SoundHotkeys\\Sounds");
		// The hint carries its keys as elements, never as markup of the message.
		expect(textOf(`${form} .settings-hint`)).toBe("Use Ctrl + / − to zoom in or out. Ctrl 0 to reset the zoom.");
		expect(all("kbd", one(`${form} .settings-hint`)).map(cap => cap.textContent)).toEqual(["Ctrl", "+", "−", "Ctrl", "0"]);
	});

	test("changes nothing until it is saved: closed, the draft is dropped", async () => {
		choose(nth(`${form} ms-dropdown`, 0), "Русский");
		choose(nth(`${form} ms-dropdown`, 1), "Light");
		choose(nth(`${form} ms-dropdown`, 2), "Headphones");
		dragSlider(nth(`${form} ms-slider`, 0), 0.25);
		click(nth(`${form} ms-toggler`, 0));
		expect(isOn(nth(`${form} ms-toggler`, 0))).toBe(false);
		// The volume is heard while the slider moves; nothing is written for it.
		expect(app.callsTo("setDeviceVolumeLive")).toEqual([["main", 0.25]]);
		// The theme is seen while it is picked, as the preview of the choice.
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		click(footerButton("Close"));
		await settle();
		expect(isOpen()).toBe(false);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		expect(app.callsTo("setMainDevice")).toHaveLength(0);
		expect(app.savedSettings().locale).toBe("en");
		expect(document.documentElement.lang).toBe("en");
		// The previewed theme went back with the draft: what is saved is what is shown.
		expect(document.documentElement.hasAttribute("data-theme")).toBe(false);

		// Opened again, the form starts over from what is saved.
		await openSettings();
		expect(selected(nth(`${form} ms-dropdown`, 0))).toBe("English");
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Dark");
		expect(selected(nth(`${form} ms-dropdown`, 2))).toBe("Speakers");
		expect(sliderValue(nth(`${form} ms-slider`, 0))).toBe(0.8);
		expect(isOn(nth(`${form} ms-toggler`, 0))).toBe(true);
	});

	test("saves the draft on Save, closes, and the interface follows at once", async () => {
		choose(nth(`${form} ms-dropdown`, 0), "Русский");
		choose(nth(`${form} ms-dropdown`, 1), "Light");
		choose(nth(`${form} ms-dropdown`, 2), "Headphones");
		choose(nth(`${form} ms-dropdown`, 4), "Quit");
		dragSlider(nth(`${form} ms-slider`, 0), 0.25);
		click(nth(`${form} ms-toggler`, 0));
		click(nth(`${form} ms-toggler`, 1));
		click(footerButton("Save"));
		await settle();

		expect(isOpen()).toBe(false);
		expect(app.callsTo("saveSettings")).toHaveLength(1);
		// The devices are saved with the rest, as the form shows them, not through the commands
		// of the popup.
		expect(app.callsTo("saveSettings")[0]![0]).toEqual({
			locale: "ru",
			theme: "light",
			quickActionKeys: { stopSounds: [42, 44] },
			soundsLocation: "C:\\SoundHotkeys\\Sounds",
			closeAction: "exit",
			minimizeToTaskbar: false,
			pttKeys: [29, 47],
			processKeysOnRelease: true,
			mainDevice: "Headphones",
			mainDeviceVolume: 0.25,
			secondaryDevice: "",
			secondaryDeviceVolume: 1,
		});
		expect(app.callsTo("setMainDevice")).toHaveLength(0);
		expect(app.callsTo("setSecondaryDevice")).toHaveLength(0);
		expect(app.savedSettings()).toMatchObject({ locale: "ru", theme: "light", mainDevice: "Headphones", mainDeviceVolume: 0.25, closeAction: "exit", minimizeToTaskbar: false });
		// The language of the document, and of the command that opened the form. The theme that
		// was saved stays on: the preview and the save are the same one.
		expect(document.documentElement.lang).toBe("ru");
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		expect(textOf(`${settingsButton} span`)).toBe("Настройки");
	});

	test("sets, clears, or leaves the secondary device through its own command", async () => {
		app.actions.setSecondaryDevice("dev");
		await settle();
		expect(app.callsTo("setSecondaryDevice").at(-1)).toEqual(["dev"]);
		expect(app.savedSettings()).toMatchObject({ secondaryDevice: "dev", secondaryDeviceVolume: 1 });

		// An empty device is no secondary device.
		app.actions.setSecondaryDevice("");
		await settle();
		expect(app.savedSettings()).toMatchObject({ secondaryDevice: "", secondaryDeviceVolume: 1 });

		// A volume alone leaves the device as it was.
		app.actions.setSecondaryDevice("dev");
		await settle();
		app.actions.setSecondaryDevice(undefined, 0.5);
		await settle();
		expect(app.callsTo("setSecondaryDevice").at(-1)).toEqual([undefined, 0.5]);
		expect(app.savedSettings()).toMatchObject({ secondaryDevice: "dev", secondaryDeviceVolume: 0.5 });
	});

	test("goes back without saving from its Back button, and from Escape, but not while a hotkey is recorded", async () => {
		await openSettings();
		expect(textOf(`${form} .settings-back span`)).toBe("Назад к панели");
		choose(nth(`${form} ms-dropdown`, 0), "English");
		click(one(`${form} .settings-back`));
		expect(isOpen()).toBe(false);
		expect(app.savedSettings().locale).toBe("ru");

		// The theme previewed goes back with the draft over the Escape that closes the form.
		await openSettings();
		choose(nth(`${form} ms-dropdown`, 1), "Тёмная");
		expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
		document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true }));
		expect(isOpen()).toBe(false);
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");

		await openSettings();
		// A hotkey is being recorded: the keys the backend hears are what the recorder shows.
		click(nth(`${form} ms-keyrecorder`, 0));
		await settle();
		expect(nth(`${form} ms-keyrecorder`, 0).classList.contains("recording")).toBe(true);
		app.pressKeys([29, 45]);
		expect(keysOf(nth(`${form} ms-keyrecorder`, 0))).toEqual(["Ctrl", "X"]);
		// The first Escape cancels the recording alone; the form stays.
		document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
		app.escapeKeys();
		document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true }));
		expect(isOpen()).toBe(true);
		expect(nth(`${form} ms-keyrecorder`, 0).classList.contains("recording")).toBe(false);

		document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true }));
		expect(isOpen()).toBe(false);
		expect(app.callsTo("saveSettings")).toHaveLength(1);

		// A recording still running when the form goes away is stopped.
		await openSettings();
		click(nth(`${form} ms-keyrecorder`, 1));
		await settle();
		click(footerButton("Закрыть"));
		await settle();
		expect(app.callsTo("stopKeyRecordingSession")).toHaveLength(1);
		expect(nth(`${form} ms-keyrecorder`, 1).classList.contains("recording")).toBe(false);
	});

	test("stays open with its draft when the backend refuses to save, says so, and lets it be tried again", async () => {
		app.clearHistory();
		await openSettings();
		choose(nth(`${form} ms-dropdown`, 0), "English");
		app.failNext("saveSettings", { code: "settings.saveFailed", message: "Settings.json is locked by another process", retryable: true });
		click(footerButton("Сохранить"));
		await settle();

		expect(isOpen()).toBe(true);
		expect(selected(nth(`${form} ms-dropdown`, 0))).toBe("English");
		expect(app.savedSettings().locale).toBe("ru");
		// Said in the language the interface still has, and without the text of the backend.
		const dialog = one("ms-messagemodal");
		expect(textOf("h1", dialog)).toBe("Настройки");
		expect(textOf(".modal-body p", dialog)).toBe("Не удалось сохранить настройки.");
		expect(textOf(".modal-body p", dialog)).not.toContain("Settings.json");
		click(byText("button", "ОК", dialog));
		await settle();

		// The same draft, a second try.
		click(footerButton("Сохранить"));
		await settle();
		expect(isOpen()).toBe(false);
		expect(app.callsTo("saveSettings")).toHaveLength(2);
		expect(app.savedSettings().locale).toBe("en");
		expect(document.documentElement.lang).toBe("en");
	});

	test("refuses a location that is not one, and keeps the rest of the draft", async () => {
		app.clearHistory();
		await openSettings();
		const input = one<HTMLInputElement>(`${form} ms-fileselector input`);
		input.value = "Sounds";
		input.dispatchEvent(new Event("change", { bubbles: true }));
		click(footerButton("Save"));
		await settle();
		expect(isOpen()).toBe(true);
		expect(input.classList.contains("warn")).toBe(true);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		click(footerButton("Close"));
		await settle();
	});

	test("applies the zoom as its slider moves, and follows the zoom changed elsewhere", async () => {
		app.clearHistory();
		await openSettings();
		const zoom = nth(`${form} ms-slider`, 2);
		expect(sliderValue(zoom)).toBe(1);
		dragSlider(zoom, 1.5);
		expect(app.callsTo("zoomSet")).toEqual([[1.5]]);
		expect(sliderValue(zoom)).toBe(1.5);
		// The shortcuts of the window go the same way.
		window.dispatchEvent(new KeyboardEvent("keyup", { key: "-", ctrlKey: true }));
		expect(app.callsTo("zoomIncrement")).toEqual([[-0.1]]);
		expect(sliderValue(zoom)).toBeCloseTo(1.4);
		window.dispatchEvent(new KeyboardEvent("keyup", { key: "0", ctrlKey: true }));
		expect(sliderValue(zoom)).toBe(1);
		// The zoom is not a setting: it is not saved with them.
		click(footerButton("Save"));
		await settle();
		expect(app.callsTo("saveSettings")[0]![0]).not.toHaveProperty("zoom");
		click(footerButton("Close"));
		await settle();
	});

	test("follows a language saved from elsewhere while it is open, as long as none was picked here", async () => {
		app.clearHistory();
		await openSettings();
		expect(selected(nth(`${form} ms-dropdown`, 0))).toBe("English");
		// The tray menu, say, while the form is open.
		window.actions.saveSettings({ locale: "ru" });
		await settle();
		expect(selected(nth(`${form} ms-dropdown`, 0))).toBe("Русский");
		expect(textOf(`${form} .settings-back span`)).toBe("Назад к панели");
		expect(app.callsTo("saveSettings")).toHaveLength(1);
		// The theme follows the same way, and the window shows it at once.
		window.actions.saveSettings({ theme: "dark" });
		await settle();
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Тёмная");
		expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
		// Saving from here saves what was saved from elsewhere, not one from before it changed.
		choose(nth(`${form} ms-dropdown`, 0), "English");
		click(footerButton("Сохранить"));
		await settle();
		expect(app.savedSettings()).toMatchObject({ locale: "en", theme: "dark" });
		expect(textOf(`${settingsButton} span`)).toBe("Settings");
	});

	test("keeps the theme previewed here when the settings change from elsewhere", async () => {
		app.clearHistory();
		await openSettings();
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Dark");
		choose(nth(`${form} ms-dropdown`, 1), "Light");
		// The preview of the pick, and nothing written for it.
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		expect(app.savedSettings().theme).toBe("dark");
		expect(app.callsTo("saveSettings")).toHaveLength(0);

		// A telling that carries no change of its own (the backend tells before it saves): the
		// preview stays on the window, and the list keeps the pick.
		raise("settingsChanged", app.savedSettings());
		await settle();
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Light");

		// The looping switched on elsewhere — saved with the rest of the settings, and the
		// window told of them, as the hotkey of the looping does. What changed is applied,
		// and the preview still holds.
		window.actions.saveSettings({
			quickActionStates: { ...app.savedSettings().quickActionStates, toggleSoundLooping: true },
		});
		await settle();
		expect(isOn(one("#toggler-loopSounds"))).toBe(true);
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Light");

		// Left through the button without a save: the window goes back to the dark that is
		// saved, and the looping of elsewhere stays what the backend has.
		click(footerButton("Close"));
		await settle();
		expect(isOpen()).toBe(false);
		expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
		expect(isOn(one("#toggler-loopSounds"))).toBe(true);
		expect(app.savedSettings()).toMatchObject({ theme: "dark" });

		// Opened again, the draft starts over — and saving it now saves the light of the pick
		// without touching the looping that was switched on elsewhere.
		await openSettings();
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Dark");
		choose(nth(`${form} ms-dropdown`, 1), "Light");
		click(footerButton("Save"));
		await settle();
		expect(isOpen()).toBe(false);
		expect(app.savedSettings()).toMatchObject({ theme: "light" });
		expect(app.savedSettings().quickActionStates.toggleSoundLooping).toBe(true);
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");

		// Opened again, what is saved is what is shown: Light, with the looping still on.
		await openSettings();
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Light");
		expect(isOn(one("#toggler-loopSounds"))).toBe(true);

		// The dark again, for the runs that follow.
		choose(nth(`${form} ms-dropdown`, 1), "Dark");
		click(footerButton("Save"));
		await settle();
		expect(app.savedSettings()).toMatchObject({ theme: "dark" });
		expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
	});

	test("takes the previewed theme back to the saved one over Escape, and keeps what changed elsewhere", async () => {
		app.clearHistory();
		await openSettings();
		choose(nth(`${form} ms-dropdown`, 1), "Light");
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");

		// The looping switched on elsewhere while the pick is still only a preview.
		window.actions.saveSettings({
			quickActionStates: { ...app.savedSettings().quickActionStates, toggleSoundLooping: true },
		});
		await settle();
		expect(isOn(one("#toggler-loopSounds"))).toBe(true);
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");

		document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true }));
		expect(isOpen()).toBe(false);
		// The dark that is saved is back on the window; the looping stays what the backend has.
		expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
		expect(isOn(one("#toggler-loopSounds"))).toBe(true);
		expect(app.savedSettings()).toMatchObject({ theme: "dark" });

		// The looping off again, for the runs that follow.
		window.actions.saveSettings({
			quickActionStates: { ...app.savedSettings().quickActionStates, toggleSoundLooping: false },
		});
		await settle();
		expect(isOn(one("#toggler-loopSounds"))).toBe(false);
	});

	test("keeps the previewed theme through a refused save, and drops it alone when the form is left", async () => {
		app.clearHistory();
		await openSettings();
		choose(nth(`${form} ms-dropdown`, 1), "Light");
		app.failNext("saveSettings", { code: "settings.saveFailed", message: "Settings.json is locked by another process", retryable: true });
		click(footerButton("Save"));
		await settle();

		// The form stays, and the pick and the preview are still the same one.
		expect(isOpen()).toBe(true);
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Light");
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		expect(app.savedSettings().theme).toBe("dark");
		// Said in the language the interface still has, and without the text of the backend.
		// The last dialog on the page: an older one may still be going away.
		const dialog = all("ms-messagemodal").at(-1)!;
		expect(textOf("h1", dialog)).toBe("Settings");
		expect(textOf(".modal-body p", dialog)).toBe("The settings could not be saved.");
		expect(textOf(".modal-body p", dialog)).not.toContain("Settings.json");
		click(byText("button", "OK", dialog));
		await settle();

		// Left without a save: the window goes back to the dark that is saved.
		click(footerButton("Close"));
		await settle();
		expect(isOpen()).toBe(false);
		expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
		expect(app.savedSettings()).toMatchObject({ theme: "dark" });
	});

	test("keeps the volume drafted here when the settings change from elsewhere", async () => {
		app.clearHistory();
		await openSettings();
		expect(sliderValue(nth(`${form} ms-slider`, 0))).toBe(0.25);
		dragSlider(nth(`${form} ms-slider`, 0), 0.5);
		// The volume is heard while the slider moves, and written by nothing else.
		expect(app.callsTo("setDeviceVolumeLive")).toEqual([["main", 0.5]]);

		// The looping switched on elsewhere: its telling carries the volume as it is saved,
		// and the draft of the slider is not the telling's to drop.
		window.actions.saveSettings({
			quickActionStates: { ...app.savedSettings().quickActionStates, toggleSoundLooping: true },
		});
		await settle();
		expect(sliderValue(nth(`${form} ms-slider`, 0))).toBe(0.5);
		expect(app.savedSettings().mainDeviceVolume).toBe(0.25);

		// Left without a save, the draft is dropped whole, and what is saved is shown again.
		click(footerButton("Close"));
		await settle();
		await openSettings();
		expect(sliderValue(nth(`${form} ms-slider`, 0))).toBe(0.25);
		expect(app.savedSettings().mainDeviceVolume).toBe(0.25);

		// The looping off again, for the runs that follow.
		window.actions.saveSettings({
			quickActionStates: { ...app.savedSettings().quickActionStates, toggleSoundLooping: false },
		});
		await settle();
	});
});
