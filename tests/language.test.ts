/**
 * Changing the language of the interface, English to Russian and back, while the window is
 * open: nothing is reloaded, and what the window shows, plays and has open stays
 * (`004-localization.md` §1 and §5 of the fork).
 */

import { afterAll, beforeAll, describe, expect, test, vi } from "vitest";
import { languageChanged } from "../src/i18n";
import MSR from "../src/renderer/msr";
import Actions from "../src/renderer/util/actions";
import {
	all, childRow, choose, click, groupRows, mountApp, nth, one, playSound, progressOf, raise, rowOf, settingsButton, settle,
	textOf, tooltipOf, typeInto, type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp();
});

afterAll(async () => {
	await app.stop();
});

const form = "ms-settings";
const isOpen = (): boolean => one("#panel-right").classList.contains("settings-open");
const soundsTitle = "ms-soundlist .sounds-section .section-title";
const groupsTitle = "ms-soundlist .groups-section .section-title";
const last = <T extends Element>(selector: string): T => all<T>(selector).at(-1)!;
const button = (root: ParentNode, label: string): HTMLElement => all<HTMLElement>("button", root).find(candidate => {
	// A command with an icon carries its name in a span of its own.
	return (candidate.querySelector("span") ?? candidate).textContent?.trim() === label;
})!;
const titlebarLabels = (): Array<string | null> => all("ms-titlebar button").map(button => button.getAttribute("aria-label"));
const badges = (): Array<string | undefined> => all(groupRows).map(row => row.querySelector(".group-mode-badge")?.textContent);
const hotkeyLabels = (): Array<string | undefined> => all("ms-soundlist ms-sound")
	.map(item => nth(".root span", 1, item).textContent);
const instances = (): string[] => MSR.instance.playback.following.map(instance => instance.instanceId);

/** Saves a language from the settings form, as the user does: the button says `save` in the
 * language the interface has at the time. */
async function saveLanguage(option: string, save: string): Promise<void> {
	if (!isOpen()) {
		click(one(settingsButton));
		await settle();
	}
	choose(one(`${form} ms-dropdown`), option);
	click(button(one(`${form} .settings-footer`), save));
	await settle();
	expect(isOpen()).toBe(false);
}

/** Lets a closed dialog finish closing. */
const gone = (): Promise<void> => new Promise<void>(resolve => setTimeout(resolve, 350));

describe("the language of the interface", () => {
	test("is English for a profile that never chose one, everywhere", () => {
		expect(document.documentElement.lang).toBe("en");
		// The markup of the page, the elements built in code, the tooltips: one language.
		expect(titlebarLabels()).toEqual(["Close", "Maximize or restore", "Minimize"]);
		expect(textOf(soundsTitle)).toBe("Sounds (4)");
		expect(textOf(groupsTitle)).toBe("Groups (3)");
		expect(textOf(`${settingsButton} span`)).toBe("Settings");
		expect(all("#devicesettings .label").map(label => label.textContent)).toEqual(["Main device", "Secondary device"]);
		expect(textOf("#quicksettings .label")).toBe("Quick settings");
		expect(all("#quicksettings .toggler-label").map(label => label.textContent)).toEqual(["Keybinds", "Overlap sounds", "Loop sounds"]);
		expect(badges()).toEqual(["[Shuffle]", "[Sequence]", "[Random]"]);
		expect(hotkeyLabels()).toEqual(["F1", "No Keybind", "No Keybind", "No Keybind"]);
		expect(tooltipOf("#btndevicesettings")).toBe("Audio Devices");
		expect(tooltipOf("#btnquicksettings")).toBe("Quick Settings");
		expect(tooltipOf("#button-stopAll")).toBe("Stop All");
		expect(tooltipOf("#button-addSoundboard")).toBe("Add Soundboard");
		expect(tooltipOf("#update-button")).toBe("Restart and update");
		expect(tooltipOf("#open-folder-button")).toBe("Open Folder");
		// The name of the application is not translated.
		expect(tooltipOf("#logo")).toBe("SoundHotkeys v0.1.0");
		expect(textOf("ms-titlebar span")).toBe("SoundHotkeys");
		expect(one<HTMLInputElement>("#soundlist-searchbox").placeholder).toBe("Search…");
	});

	test("changes to Russian at once, with nothing reloaded and nothing lost", async () => {
		// A state worth keeping: an open group, a search, a sound that plays.
		const reactions = rowOf("Reactions");
		click(reactions.querySelector("button.toggle"));
		await settle();
		typeInto(one<HTMLInputElement>("#soundlist-searchbox"), "Rea");
		await settle();
		playSound("Applause");
		app.advance(1500);
		// A sound of the group plays too, on its own.
		raise("playing", ["board-default", "g-reactions", "r2"]);
		await settle();
		expect(one("ms-seekbar").classList.contains("visible")).toBe(true);

		const before = {
			list: one("ms-soundlist"),
			reactions,
			seekbar: one("ms-seekbar"),
			instances: instances(),
			handlers: window.events.play.getHandlerCount() + window.events.playbackEvent.getHandlerCount(),
		};
		const translations = vi.fn();
		languageChanged.addHandler(translations);
		const dictionary = vi.spyOn(app, "getLocalization");

		await saveLanguage("Русский", "Save");

		// Saved, and asked of the backend for its dictionary of the language.
		expect(app.savedSettings().locale).toBe("ru");
		expect(dictionary).toHaveBeenCalledTimes(1);
		expect(app.callsTo("saveSettings")[0]![0]).toMatchObject({ locale: "ru" });
		expect(document.documentElement.lang).toBe("ru");
		// The window was not reloaded: the same elements, the same subscriptions, the same copy.
		expect(one("ms-soundlist")).toBe(before.list);
		expect(rowOf("Reactions")).toBe(before.reactions);
		expect(one("ms-seekbar")).toBe(before.seekbar);
		expect(window.events.play.getHandlerCount() + window.events.playbackEvent.getHandlerCount()).toBe(before.handlers);
		expect(instances()).toEqual(before.instances);
		expect(textOf("ms-seekbar span")).toBe("00:01");
		// The group is still open, with what it shows: the rows gone through in the cycle, the
		// one that plays. (The rows say the new language: they are drawn again from the same items.)
		expect(reactions.querySelector(".group-body")?.hasAttribute("hidden")).toBe(false);
		const children = all<HTMLElement>(":scope > .child-row", reactions.querySelector(".group-body")!);
		expect(children.map(row => row.dataset.uuid)).toEqual(["r1", "r2", "r3", "r4"]);
		expect(children.filter(row => row.classList.contains("played")).map(row => row.dataset.uuid)).toEqual(["r1", "r3"]);
		expect(children.filter(row => row.classList.contains("playing")).map(row => row.dataset.uuid)).toEqual(["r2"]);
		expect(childRow(reactions, "r2").querySelector("button.child-play i")?.textContent).toBe("stop");
		// The search still filters, the counter is where it was.
		expect(all<HTMLElement>(groupRows).map(row => row.style.display)).toEqual(["", "none", "none"]);
		expect(progressOf("Reactions")).toBe("2/4");
		// Told once, for everything shown.
		expect(translations).toHaveBeenCalledTimes(1);
		expect(translations).toHaveBeenCalledWith("ru");
		languageChanged.removeHandler(translations);

		// Russian, everywhere, and only Russian.
		expect(titlebarLabels()).toEqual(["Закрыть", "Развернуть или восстановить", "Свернуть"]);
		expect(textOf(soundsTitle)).toBe("Звуки (4)");
		expect(textOf(groupsTitle)).toBe("Группы (3)");
		expect(textOf(`${settingsButton} span`)).toBe("Настройки");
		expect(one<HTMLElement>(settingsButton).title).toBe("Настройки");
		expect(badges()).toEqual(["[Без повторов]", "[По порядку]", "[Случайно]"]);
		expect(hotkeyLabels()).toEqual(["F1", "Нет хоткея", "Нет хоткея", "Нет хоткея"]);
		expect(all("#devicesettings .label").map(label => label.textContent)).toEqual(["Основное устройство", "Дополнительное устройство"]);
		expect(textOf("#quicksettings .label")).toBe("Быстрые настройки");
		expect(all("#quicksettings .toggler-label").map(label => label.textContent)).toEqual(["Хоткеи", "Наложение звуков", "Зациклить звуки"]);
		expect(tooltipOf("#btndevicesettings")).toBe("Устройства вывода");
		expect(tooltipOf("#btnquicksettings")).toBe("Быстрые настройки");
		expect(tooltipOf("#button-stopAll")).toBe("Остановить всё");
		expect(tooltipOf("#button-addSoundboard")).toBe("Добавить панель");
		expect(tooltipOf("#update-button")).toBe("Перезапустить и обновить");
		expect(tooltipOf("#logo")).toBe("SoundHotkeys v0.1.0");
		expect(one<HTMLInputElement>("#soundlist-searchbox").placeholder).toBe("Поиск…");
		expect(tooltipOf("#slider-mainDeviceVolume")).toBe("100%");
		// The commands of a group, and of its rows.
		expect(all(".group-header button", reactions).map(control => control.getAttribute("aria-label")))
			.toEqual(["Развернуть или свернуть группу", "Запустить группу", "Добавить файлы в группу", "Действия с группой"]);
		// The row that plays says "stop"; the others "play".
		expect(childRow(reactions, "r2").querySelector("button.child-play")?.getAttribute("aria-label")).toBe("Остановить");
		expect(childRow(reactions, "r1").querySelector("button.child-play")?.getAttribute("aria-label")).toBe("Воспроизвести");
		expect(one<HTMLElement>("button.child-remove", childRow(reactions, "r2")).title).toBe("Убрать из группы");
		// The names are the user's own, and stay as they typed them.
		expect(reactions.querySelector(".group-name")?.textContent).toBe("Reactions");
		expect(childRow(reactions, "r2").querySelector(".child-name")?.textContent).toBe("reaction_02");
		// "Default" is the interface's; the devices are the system's own names.
		expect(textOf("#dropdown-mainDevice .dropdown-text")).toBe("Default");
		expect(all("ms-dropdownitem", one("#dropdown-mainDevice")).map(item => item.textContent)).toEqual(["Default", "Speakers", "Headphones", "CABLE Input"]);
	});

	test("changes back to English the same way", async () => {
		const reactions = rowOf("Reactions");
		const seekbar = one("ms-seekbar");
		const playing = instances();

		await saveLanguage("English", "Сохранить");

		expect(document.documentElement.lang).toBe("en");
		expect(app.savedSettings().locale).toBe("en");
		expect(app.callsTo("saveSettings")[1]![0]).toMatchObject({ locale: "en" });
		expect(rowOf("Reactions")).toBe(reactions);
		expect(one("ms-seekbar")).toBe(seekbar);
		expect(instances()).toEqual(playing);
		expect(titlebarLabels()).toEqual(["Close", "Maximize or restore", "Minimize"]);
		expect(textOf(soundsTitle)).toBe("Sounds (4)");
		expect(textOf(`${settingsButton} span`)).toBe("Settings");
		expect(badges()).toEqual(["[Shuffle]", "[Sequence]", "[Random]"]);
		expect(hotkeyLabels()).toEqual(["F1", "No Keybind", "No Keybind", "No Keybind"]);
		expect(all("#quicksettings .toggler-label").map(label => label.textContent)).toEqual(["Keybinds", "Overlap sounds", "Loop sounds"]);
		expect(tooltipOf("#btndevicesettings")).toBe("Audio Devices");
		expect(childRow(reactions, "r2").querySelector("button.child-play")?.getAttribute("aria-label")).toBe("Stop");
		expect(childRow(reactions, "r1").querySelector("button.child-play")?.getAttribute("aria-label")).toBe("Play");
		expect(one<HTMLInputElement>("#soundlist-searchbox").placeholder).toBe("Search…");

		// The settings form says the new language the next time it opens.
		click(one(settingsButton));
		await settle();
		expect(textOf(`${form} .settings-header h1`)).toBe("Settings");
		expect(textOf(`${form} .settings-back span`)).toBe("Back to the soundboard");
		expect(all(`${form} .settings-section-title`).map(title => title.textContent)[0]).toBe("Language");
		expect(textOf(`${form} .settings-footer button:last-child`)).toBe("Save");
		click(button(one(`${form} .settings-footer`), "Close"));
		await settle();
	});

	test("follows the language saved anywhere else, and only when it changed", async () => {
		// From the tray menu, say: an event, no form.
		const translations = vi.fn();
		languageChanged.addHandler(translations);

		// Another setting saved, the same language: nothing is translated again.
		window.actions.saveSettings({ minToTray: false });
		await settle();
		expect(translations).not.toHaveBeenCalled();
		expect(document.documentElement.lang).toBe("en");

		window.actions.saveSettings({ locale: "ru" });
		await settle();
		expect(translations).toHaveBeenCalledTimes(1);
		expect(document.documentElement.lang).toBe("ru");
		expect(textOf(soundsTitle)).toBe("Звуки (4)");

		window.actions.saveSettings({ locale: "en" });
		await settle();
		expect(translations).toHaveBeenCalledTimes(2);
		expect(textOf(soundsTitle)).toBe("Sounds (4)");
		languageChanged.removeHandler(translations);
	});
});

describe("Russian where it counts", () => {
	test("counts the entries of a group in the question about deleting it", async () => {
		await saveLanguage("Русский", "Save");
		const reactions = rowOf("Reactions");

		// The menu of the group speaks Russian too.
		click(reactions.querySelector("button.menu"));
		const menu = one(".group-context-menu");
		expect(all(".group-context-menu-item span", menu).map(label => label.textContent))
			.toEqual(["Изменить", "Переименовать", "Добавить файлы", "Сбросить прогресс", "Разгруппировать", "Удалить"]);
		click(button(menu, "Удалить"));
		await settle();
		expect(document.querySelector(".group-context-menu")).toBeNull();

		const question = last("ms-confirmmodal");
		expect(textOf("h1", question)).toBe("Удаление группы");
		// The name is the user's own text, as an element of the sentence, never markup.
		expect(textOf(".modal-body p", question))
			.toBe("Удалить группу Reactions и убрать из панели 4 записи? Аудиофайлы на диске останутся на месте.");
		expect(textOf(".modal-body p b", question)).toBe("Reactions");
		expect(all(".modal-footer button", question).map(control => control.textContent)).toEqual(["Отмена", "Удалить"]);
		click(button(question, "Отмена"));
		expect(app.callsTo("deletePlayable")).toHaveLength(0);
		await gone();
		expect(all("ms-confirmmodal")).toHaveLength(0);
	});

	test("counts one entry, a few and many, each in its own words", async () => {
		const sound = (uuid: string): Parameters<typeof window.actions.addSounds>[0][number] =>
			({ uuid, name: uuid, volume: 1, keys: [], path: `C:\\${uuid}.mp3`, isGroup: false });
		const askToDelete = async (name: string): Promise<void> => {
			click(rowOf(name).querySelector("button.menu"));
			click(button(one(".group-context-menu"), "Удалить"));
			await settle();
		};
		const cancel = async (): Promise<void> => {
			click(button(last("ms-confirmmodal"), "Отмена"));
			await gone();
		};

		const single = await window.actions.createEmptyGroup("board-default", "Один", "shuffle");
		const many = await window.actions.createEmptyGroup("board-default", "Пять", "shuffle");
		await window.actions.addSounds([sound("only")], single.uuid, false);
		await window.actions.addSounds(["m1", "m2", "m3", "m4", "m5"].map(sound), many.uuid, false);
		await settle();

		await askToDelete("Один");
		expect(textOf("ms-confirmmodal .modal-body p", last("ms-confirmmodal"))).toMatch(/^Удалить группу Один и убрать из панели 1 запись\?/);
		await cancel();
		await askToDelete("Пять");
		expect(textOf("ms-confirmmodal .modal-body p", last("ms-confirmmodal"))).toMatch(/^Удалить группу Пять и убрать из панели 5 записей\?/);
		await cancel();
		expect(app.callsTo("deletePlayable")).toHaveLength(0);
	});

	test("names what is being added in the plural", async () => {
		app.clearHistory();
		// One file is a dialog of its own; from two on, the title counts them.
		const titleOfTheAddingDialog = async (count: number, tag: string): Promise<string> => {
			void Actions.addSounds(Array.from({ length: count }, (_, index) => `C:\\sound${index}.mp3`), "board-default");
			await settle();
			const title = textOf("h1", last(tag));
			expect(app.callsTo("getSoundDataFromPaths").at(-1)?.[0]).toHaveLength(count);
			click(button(last(tag), "Закрыть"));
			await gone();
			expect(all(tag)).toHaveLength(0);
			return title;
		};
		expect(await titleOfTheAddingDialog(1, "ms-soundmodal")).toBe("Добавление звука");
		expect(await titleOfTheAddingDialog(2, "ms-multisoundmodal")).toBe("Добавление 2 звуков");
		expect(await titleOfTheAddingDialog(5, "ms-multisoundmodal")).toBe("Добавление 5 звуков");
		expect(await titleOfTheAddingDialog(21, "ms-multisoundmodal")).toBe("Добавление 21 звука");
		expect(app.callsTo("addSounds")).toHaveLength(0);
	});
});
