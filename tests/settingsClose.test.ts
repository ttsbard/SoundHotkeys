/**
 * The starting and the behavior of the window is one block
 * (`docs/roadmaps/07-startup-and-window.md`): two flags of starting with Windows — the second
 * only while the first is on — and two lists of their own, of what the `−` and the × of the
 * title bar do. What the shell does with them is its own (`window.rs` and `autostart.rs` of
 * the Tauri crate). What is checked here is the page: that it offers the block where the two
 * flags of a close were, that each control is written as it changes and alone, that the second
 * flag cannot be set while the first is off, and that a refused write puts the field back.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import {
	all, choose, click, holdSaves, mountApp, nth, one, settingsButton, settle, textOf, type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

/** Whatever a test before left holding the answers of a command. */
beforeEach(() => {
	vi.restoreAllMocks();
});

beforeAll(async () => {
	// A new profile: the × leaves the application in its tray, the "−" minimizes on the
	// taskbar, and neither way of starting with Windows is on.
	app = await mountApp();
});

afterAll(async () => {
	await app.stop();
});

const form = "ms-settings";
const isOpen = (): boolean => one("#panel-right").classList.contains("settings-open");
/** The togglers of the block, in its order: the launch with Windows, a start minimized with it. */
const startTogglers = (): Element[] => all(`${form} ms-toggler`).slice(0, 2);
const onLogin = (): Element => startTogglers()[0]!;
const minimized = (): Element => startTogglers()[1]!;
const isOn = (toggler: Element): boolean => toggler.querySelector(".toggler-box")?.classList.contains("toggled") ?? false;
const isDisabled = (toggler: Element): boolean => toggler.classList.contains("disabled");
/** The two lists of the block, after the four the form had before it. */
const minimizeDropdown = (): Element => nth(`${form} ms-dropdown`, 4);
const closeDropdown = (): Element => nth(`${form} ms-dropdown`, 5);
const shown = (dropdown: Element): string => dropdown.querySelector(".dropdown-text")?.textContent ?? "";
const labels = (): Array<string | null> => all(`${form} .toggler-label`, one(form)).map(label => label.textContent);
const openSettings = async (): Promise<void> => {
	click(one(settingsButton));
	await settle();
};
const back = async (): Promise<void> => {
	click(one(`${form} .settings-back`));
	await settle();
};
/** Every patch the form saved, in order. */
const patches = (): Array<Record<string, unknown>> => app.callsTo("saveSettings").map(call => call[0] as Record<string, unknown>);
/** The dialog the form opened last: an older one may still be going away. */
const lastDialog = (): HTMLElement => all<HTMLElement>("ms-messagemodal").at(-1)!;
/** The fallback a modal goes away by, when its transition never ends in jsdom. */
const gone = (): Promise<void> => new Promise<void>(resolve => setTimeout(resolve, 350));
const dismiss = async (): Promise<void> => {
	click(all<HTMLButtonElement>("button", lastDialog()).at(-1)!);
	await gone();
};

describe("the block of starting and window behavior", () => {
	test("is two flags of starting and two lists where the two flags of a close were, said in the language shown", async () => {
		await openSettings();
		// The lists of the form: the language, the theme, the two devices, and the two of the
		// block. The three togglers: the launch with Windows, a start minimized with it, and
		// the keybinds of the release.
		expect(all(`${form} ms-dropdown`)).toHaveLength(7);
		expect(startTogglers()).toHaveLength(2);
		expect(labels()).toEqual([
			"Run at Windows sign-in",
			"Start minimized to the tray",
			"Process keybinds only on key release",
			"Check at startup",
			"Check periodically",
		]);
		// A new profile: neither way of starting with Windows is on, the "−" stays on the
		// taskbar, the × leaves the application in its tray.
		expect(startTogglers().map(isOn)).toEqual([false, false]);
		expect(isDisabled(minimized())).toBe(true);
		expect(shown(minimizeDropdown())).toBe("On the taskbar");
		expect(shown(closeDropdown())).toBe("Hide in the tray");
		// Under the list of the ×, what hiding in the tray means.
		expect(textOf(`${form} .settings-hint`)).toBe("While hidden in the tray, SoundHotkeys keeps running in the background: the hotkeys and the sounds keep working. To quit completely, use the tray menu, Alt+F4 or the close of the system.");
		// Showing the block writes nothing.
		expect(app.callsTo("saveSettings")).toHaveLength(0);

		choose(nth(`${form} ms-dropdown`, 0), "Русский");
		await settle();
		expect(labels()).toEqual([
			"Запускать при входе в Windows",
			"Запускать свёрнутым в трей",
			"Обрабатывать хоткеи только при отпускании клавиш",
			"Проверять при запуске",
			"Проверять периодически",
		]);
		expect(shown(minimizeDropdown())).toBe("На панель задач");
		expect(shown(closeDropdown())).toBe("Скрыть в трей");
		expect(textOf(`${form} .settings-hint`)).toBe("Пока окно скрыто в трее, SoundHotkeys продолжает работать в фоне: хоткеи и звуки работают. Чтобы выйти полностью, используйте меню трея, Alt+F4 или системное закрытие окна.");
		// English again, for what follows.
		choose(nth(`${form} ms-dropdown`, 0), "English");
		await settle();
	});

	test("writes each of its controls at once and alone, and the second flag follows the first", async () => {
		app.clearHistory();
		expect(startTogglers().map(isOn)).toEqual([false, false]);
		expect(isDisabled(minimized())).toBe(true);

		// The launch with Windows on: the flag of a minimized start can be set now.
		click(onLogin());
		expect(startTogglers().map(isOn)).toEqual([true, false]);
		expect(isDisabled(minimized())).toBe(false);
		await settle();
		expect(patches()).toEqual([{ startOnWindowsLogin: true }]);
		expect(app.savedSettings()).toMatchObject({ startOnWindowsLogin: true, startMinimizedToTray: false });

		// Minimized with it.
		click(minimized());
		expect(startTogglers().map(isOn)).toEqual([true, true]);
		await settle();
		expect(patches()).toEqual([{ startOnWindowsLogin: true }, { startMinimizedToTray: true }]);

		// The two lists are their own: what the "−" and the × do, each by its answer.
		choose(minimizeDropdown(), "Hide in the tray");
		await settle();
		expect(patches()).toEqual([
			{ startOnWindowsLogin: true }, { startMinimizedToTray: true }, { minimizeToTaskbar: false },
		]);
		choose(closeDropdown(), "Quit");
		await settle();
		expect(patches()).toEqual([
			{ startOnWindowsLogin: true }, { startMinimizedToTray: true }, { minimizeToTaskbar: false }, { closeAction: "exit" },
		]);
		expect(app.savedSettings()).toMatchObject({ minimizeToTaskbar: false, closeAction: "exit" });

		// Back the way they were: on the taskbar, and in the tray.
		choose(minimizeDropdown(), "On the taskbar");
		choose(closeDropdown(), "Hide in the tray");
		await settle();
		expect(patches()).toHaveLength(6);
		expect(app.savedSettings()).toMatchObject({ minimizeToTaskbar: true, closeAction: "tray" });

		// The launch with Windows off again: the flag of a minimized start is not to be set,
		// and is not written over — it stays what it is.
		click(onLogin());
		expect(startTogglers().map(isOn)).toEqual([false, true]);
		expect(isDisabled(minimized())).toBe(true);
		await settle();
		// A click on the flag that cannot be set does nothing.
		click(minimized());
		await settle();
		expect(startTogglers().map(isOn)).toEqual([false, true]);
		expect(app.callsTo("saveSettings")).toHaveLength(7);
		expect(app.savedSettings().startMinimizedToTray).toBe(true);
	});

	test("follows what changed elsewhere, and shows a flag it cannot set as it is saved", async () => {
		app.clearHistory();
		// The tray menu, say, while the form is open: the × ends the application, the "−" is
		// on the taskbar, and the launch with Windows is on, minimized to the tray.
		window.actions.saveSettings({
			closeAction: "exit", minimizeToTaskbar: false,
			startOnWindowsLogin: true, startMinimizedToTray: true,
		});
		await settle();
		expect(shown(closeDropdown())).toBe("Quit");
		expect(shown(minimizeDropdown())).toBe("Hide in the tray");
		expect(startTogglers().map(isOn)).toEqual([true, true]);
		expect(isDisabled(minimized())).toBe(false);
		// Not a change of this form: what was written is the telling alone.
		expect(patches()).toEqual([{
			closeAction: "exit", minimizeToTaskbar: false, startOnWindowsLogin: true, startMinimizedToTray: true,
		}]);

		// Off elsewhere: the flag of a minimized start cannot be set, and shows what it is.
		window.actions.saveSettings({ startOnWindowsLogin: false });
		await settle();
		expect(startTogglers().map(isOn)).toEqual([false, true]);
		expect(isDisabled(minimized())).toBe(true);
		// A click on it writes nothing.
		click(minimized());
		await settle();
		expect(startTogglers().map(isOn)).toEqual([false, true]);
		expect(patches()).toEqual([
			{
				closeAction: "exit", minimizeToTaskbar: false, startOnWindowsLogin: true, startMinimizedToTray: true,
			},
			{ startOnWindowsLogin: false },
		]);
		expect(app.savedSettings().startMinimizedToTray).toBe(true);
	});

	test("puts a refused write back, and says it", async () => {
		app.clearHistory();
		// Whatever the tests before left the block as: the × back in the tray, and the flag of
		// a minimized start off, so that the launch with Windows is what turns it on here.
		window.actions.saveSettings({ closeAction: "tray", startMinimizedToTray: false });
		await settle();
		app.clearHistory();
		app.failNext("saveSettings", { code: "settings.saveFailed", message: "Windows autostart could not be changed: access is denied", retryable: true });
		// The launch with Windows is what the registry refused to make: it goes back at once.
		// The flag of a minimized start, off while the launch was off, can be set while the
		// ask is on.
		click(onLogin());
		expect(startTogglers().map(isOn)).toEqual([true, false]);
		expect(isDisabled(minimized())).toBe(false);
		await settle();
		expect(startTogglers().map(isOn)).toEqual([false, false]);
		expect(isDisabled(minimized())).toBe(true);
		expect(textOf(".modal-body p", lastDialog())).toBe("The settings could not be saved.");
		expect(app.savedSettings().startOnWindowsLogin).toBe(false);
		await dismiss();

		// A pick of the × that the backend refused goes back the same way.
		app.clearHistory();
		app.failNext("saveSettings", { code: "settings.saveFailed", message: "Settings.json is locked by another process", retryable: true });
		choose(closeDropdown(), "Quit");
		await settle();
		expect(shown(closeDropdown())).toBe("Hide in the tray");
		expect(textOf(".modal-body p", lastDialog())).toBe("The settings could not be saved.");
		expect(app.savedSettings().closeAction).toBe("tray");
		await dismiss();
	});

	test("keeps a newer pick while the write of an older one is on its way, and nothing goes back for the refusal of that one", async () => {
		app.clearHistory();
		// The × back in the tray, whatever the tests before left it as: a pick of what is
		// saved as that is no change, and no write.
		window.actions.saveSettings({ closeAction: "tray", startOnWindowsLogin: false });
		await settle();
		app.clearHistory();
		const holders = holdSaves();
		choose(closeDropdown(), "Quit");
		expect(holders).toHaveLength(1);
		expect(shown(closeDropdown())).toBe("Quit");
		// Chosen back before the backend answered.
		choose(closeDropdown(), "Hide in the tray");
		expect(shown(closeDropdown())).toBe("Hide in the tray");

		// The first write is answered: for a moment the backend has a close that ends the
		// application, and the form does not go back to it — the newer change is on its way.
		holders[0]!();
		await settle();
		expect(holders).toHaveLength(2);
		expect(shown(closeDropdown())).toBe("Hide in the tray");
		holders[1]!();
		await settle();
		expect(patches()).toEqual([{ closeAction: "exit" }, { closeAction: "tray" }]);
		expect(app.savedSettings().closeAction).toBe("tray");
		expect(shown(closeDropdown())).toBe("Hide in the tray");

		// The same for the flags of starting, which the launch with Windows binds together.
		vi.restoreAllMocks();
		app.clearHistory();
		const started = holdSaves();
		click(onLogin());
		expect(startTogglers().map(isOn)).toEqual([true, false]);
		expect(isDisabled(minimized())).toBe(false);
		click(onLogin());
		expect(startTogglers().map(isOn)).toEqual([false, false]);
		expect(isDisabled(minimized())).toBe(true);
		started[0]!();
		await settle();
		expect(startTogglers().map(isOn)).toEqual([false, false]);
		expect(isDisabled(minimized())).toBe(true);
		started[1]!();
		await settle();
		expect(patches()).toEqual([{ startOnWindowsLogin: true }, { startOnWindowsLogin: false }]);
		expect(app.savedSettings().startOnWindowsLogin).toBe(false);
		await back();
		expect(isOpen()).toBe(false);
	});
});
