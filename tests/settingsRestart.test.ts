/**
 * A window made again — after a start, or from the tray — starts from the settings as they are
 * saved (`docs/roadmaps/06-settings-gemini.md`, task 1): nothing is written for the start, and
 * the next change is saved from there. The zoom is among them: it is the webview's own scale,
 * which the window is made with.
 */

import { afterAll, beforeAll, describe, expect, test } from "vitest";
import { all, click, mountApp, nth, one, settingsButton, settle, textOf, type MockTransport } from "./helpers/app";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp({
		settings: {
			zoomFactor: 1.5,
			theme: "light",
			locale: "ru",
			pttKeys: [29, 47],
			mainDevice: "Headphones",
			secondaryDevice: "CABLE Input",
			mainDeviceVolume: 0.4,
			secondaryDeviceVolume: 0.35,
			minimizeToTaskbar: true,
			quickActionKeys: { stopSounds: [59] },
		},
	});
});

afterAll(async () => {
	await app.stop();
});

const form = "ms-settings";
const selected = (dropdown: Element): string => dropdown.querySelector(".dropdown-text")?.textContent ?? "";
const sliderValue = (slider: Element): number => Number(one<HTMLInputElement>("input", slider).value);
const isOn = (toggler: Element): boolean => toggler.querySelector(".toggler-box")?.classList.contains("toggled") ?? false;
const keysOf = (recorder: Element): Array<string | undefined> => all(".key", recorder).map(key => key.textContent);
const isOpen = (): boolean => one("#panel-right").classList.contains("settings-open");

describe("a window made again", () => {
	test("is made with what is saved, the zoom with it, and writes nothing for it", async () => {
		// The zoom the window was made with: what the shortcuts and the slider start from.
		expect(await window.actions.zoomGet()).toBe(1.5);
		expect(document.documentElement.getAttribute("data-theme")).toBe("light");
		expect(document.documentElement.lang).toBe("ru");
		expect(textOf(`${settingsButton} span`)).toBe("Настройки");
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		expect(app.callsTo("zoomSet")).toHaveLength(0);
	});

	test("shows what is saved when the settings are opened, and writes nothing for showing it or for leaving", async () => {
		click(one(settingsButton));
		await settle();
		expect(isOpen()).toBe(true);
		expect(textOf(`${form} .settings-header h1`)).toBe("Настройки");
		expect(selected(nth(`${form} ms-dropdown`, 0))).toBe("Русский");
		expect(selected(nth(`${form} ms-dropdown`, 1))).toBe("Светлая");
		// The devices a window before picked, each by its id: shown as saved, and nothing written
		// for it. Device names are the system's own, whatever the language.
		expect(selected(nth(`${form} ms-dropdown`, 2))).toBe("Headphones");
		expect(selected(nth(`${form} ms-dropdown`, 3))).toBe("CABLE Input");
		expect([0, 1, 2].map(index => sliderValue(nth(`${form} ms-slider`, index)))).toEqual([0.4, 0.35, 1.5]);
		expect(app.savedSettings()).toMatchObject({ mainDevice: "Headphones", secondaryDevice: "CABLE Input" });
		// The "−" keeps the window on the taskbar, the × leaves the application in its tray,
		// and neither way of starting with Windows is on.
		expect(all(`${form} ms-toggler`).map(isOn)).toEqual([false, false, false, true, false]);
		expect(selected(nth(`${form} ms-dropdown`, 4))).toBe("На панель задач");
		expect(selected(nth(`${form} ms-dropdown`, 5))).toBe("Скрыть в трей");
		expect(all(`${form} ms-keyrecorder`).map(keysOf)).toEqual([["F1"], [], [], [], [], ["Ctrl", "V"]]);
		// The sounds are in the standard folder: it is said as the default one is, and the
		// reset is off, for there is nothing to reset. Shown, not written.
		expect(all(`${form} .settings-folder-path`).map(path => path.textContent))
			.toEqual([app.configDir, app.defaultMovePath]);
		const soundsButtons = all<HTMLButtonElement>(`${form} .settings-folder button`).at(-1)!;
		expect(soundsButtons.textContent).toBe("Сбросить");
		expect(soundsButtons.disabled).toBe(true);
		expect(app.callsTo("saveSettings")).toHaveLength(0);

		click(one(`${form} .settings-back`));
		await settle();
		expect(isOpen()).toBe(false);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		expect(app.savedSettings().soundsLocation).toBe("");
	});

	test("saves the next step of the zoom from the saved one, and that alone", async () => {
		app.clearHistory();
		// With the form closed: the shortcuts are the window's, and are saved all the same.
		window.dispatchEvent(new KeyboardEvent("keyup", { key: "+", ctrlKey: true }));
		await settle();
		expect(app.callsTo("saveSettings")).toEqual([[{ zoomFactor: 1.6 }]]);
		expect(app.savedSettings().zoomFactor).toBeCloseTo(1.6);
		expect(await window.actions.zoomGet()).toBeCloseTo(1.6);

		// A window made again is made with it.
		expect((await app.getInitialContent()).settings.zoomFactor).toBeCloseTo(1.6);
	});
});
