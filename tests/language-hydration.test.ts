/**
 * The language a window starts in: the dictionary of the backend, the built-in catalogs when
 * it has none, and English for a language it cannot offer
 * (`05-frontend-ui.md`, task 1 and 3).
 */

import { afterAll, beforeAll, describe, expect, test, vi } from "vitest";
import english from "../locales/en.json";
import russian from "../locales/ru.json";
import {
	all, byText, childRow, click, mountApp, one, rowOf, settle, soundItem, textOf, type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

const soundsTitle = "ms-soundlist .sounds-section .section-title";
const form = "ms-settings";

afterAll(async () => {
	await app.stop();
});

describe("a window saved in Russian", () => {
	beforeAll(async () => {
		app = await mountApp({ settings: { locale: "ru" } }, transport => {
			// An older executable has its own wording but lacks the new sound deletion messages.
			const messages: Record<string, string> = { ...russian.messages, "sounds.title": "ТРЕКИ ({count})" };
			delete messages["group.removeChildSound"];
			delete messages["cards.deleteSound.confirmGroup"];
			vi.spyOn(transport, "getLocalization").mockResolvedValue({
				revision: 12,
				requestedLocale: "ru",
				locale: "ru",
				languages: [{ locale: "ru", name: "Русский" }, { locale: "en", name: "English" }],
				messages,
				diagnostics: [],
			});
		});
	});

	test("hydrates the language from the dictionary the backend sends, before anything is shown", () => {
		expect(document.documentElement.lang).toBe("ru");
		// The wording is the backend's, not the one bundled with the page.
		expect(textOf(soundsTitle)).toBe("ТРЕКИ (4)");
		expect(textOf("ms-soundlist .groups-section .section-title")).toBe("Группы (3)");
		// The markup of the page was translated after it was hydrated, not before.
		expect(all("ms-titlebar button").map(button => button.getAttribute("aria-label")))
			.toEqual(["О программе SoundHotkeys v0.1.0", "Закрыть", "Свернуть"]);
		expect(textOf("#button-openSettings span")).toBe("Настройки");
		expect(textOf("#button-quitApp span")).toBe("Выход");
		expect(textOf("#quicksettings .label")).toBe("Быстрые настройки");
	});

	test("uses bundled Russian for missing labels and the question when deleting a group member", async () => {
		const group = rowOf("Reactions");
		click(one("button.toggle", group));
		await settle();
		const remove = one<HTMLButtonElement>("button.child-remove", childRow(group, "r2"));
		expect(remove.title).toBe("Удалить звук");
		expect(remove.getAttribute("aria-label")).toBe("Удалить звук");
		click(remove);
		await settle();
		const question = one("ms-confirmmodal");
		expect(textOf(".modal-body p", question))
			.toBe("Удалить звук reaction_02 из группы Reactions? Аудиофайл на диске останется на месте.");
		click(byText("button", "Отмена", question));
		expect(app.callsTo("deletePlayable")).toHaveLength(0);
	});

	test("labels deletion in the sound editor in Russian", async () => {
		click(one("button.card-edit", soundItem("Applause")));
		await settle();
		const editor = one("ms-soundmodal");
		expect(textOf(".modal-footer .button-warn", editor)).toBe("Удалить");
		click(byText("button", "Закрыть", editor));
	});

	test("offers the languages the backend listed, in its order, in the settings", async () => {
		click(one("#button-openSettings"));
		await settle();
		const language = one(`${form} ms-dropdown`);
		expect(all("ms-dropdownitem", language).map(item => item.textContent)).toEqual(["Русский", "English"]);
		expect(language.querySelector(".dropdown-text")?.textContent).toBe("Русский");
		expect(textOf(`${form} .settings-header h1`)).toBe("Настройки");
	});

	test("falls back on the built-in catalogs when the backend has no dictionary for the next language", async () => {
		vi.spyOn(console, "warn").mockImplementation(() => undefined);
		const asked = vi.spyOn(app, "getLocalization").mockRejectedValue(new Error("The localization service is not registered."));
		window.actions.saveSettings({ locale: "en" });
		// Asked again a few times, then the built-in English is what the window speaks.
		await new Promise<void>(resolve => setTimeout(resolve, 400));
		expect(document.documentElement.lang).toBe("en");
		expect(textOf(soundsTitle)).toBe("Sounds (4)");
		// Asked again a few times, and not all session long.
		expect(asked.mock.calls.length).toBeGreaterThan(0);
		expect(asked.mock.calls.length).toBeLessThan(6);
	});

	test("is shown in English for a language the backend cannot offer", async () => {
		// Requested Russian again, say from the tray, while the pack is gone.
		vi.spyOn(app, "getLocalization").mockResolvedValue({
			revision: 13, requestedLocale: "ru", locale: "en",
			languages: [{ locale: "en", name: "English" }],
			messages: { ...english.messages },
			diagnostics: ["The language pack \"ru\" was not found."],
		});
		window.actions.saveSettings({ locale: "ru" });
		await settle();
		expect(document.documentElement.lang).toBe("en");
		expect(textOf(soundsTitle)).toBe("Sounds (4)");
		// The saved language is still the one the form shows, by its code, next to what is offered.
		click(one("#button-openSettings"));
		await settle();
		expect(all("ms-dropdownitem", one(`${form} ms-dropdown`)).map(item => item.textContent)).toEqual(["English", "ru"]);
		expect(one(`${form} ms-dropdown .dropdown-text`).textContent).toBe("ru");
	});
});
