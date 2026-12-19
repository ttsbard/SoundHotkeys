/**
 * The translator and the two catalogs: everything `004-localization.md` §5 asks of them.
 */

import { afterEach, describe, expect, test } from "vitest";
import english from "../locales/en.json";
import russian from "../locales/ru.json";
import {
	applyLocalization, createTranslator, getLocale, languageChanged, plural, t, tDom, useLocale, type MessageKey, Translator,
} from "../src/i18n";

const en = english.messages as Record<string, string>;
const ru = russian.messages as Record<string, string>;
const pluralCategory = /\.(zero|one|two|few|many|other)$/;
const parametersOf = (message: string): string[] => [...message.matchAll(/\{\{[^{}]*\}\}|\{([A-Za-z_][A-Za-z0-9_]*)\}/g)]
	.map(match => match[1]).filter((name): name is string => name !== undefined).sort();

afterEach(() => {
	useLocale("en");
});

describe("the catalogs", () => {
	test("say what they are", () => {
		expect([english.schemaVersion, english.locale, english.name]).toEqual([1, "en", "English"]);
		expect([russian.schemaVersion, russian.locale, russian.name]).toEqual([1, "ru", "Русский"]);
	});

	test("name the same messages, a plural by its base", () => {
		const plain = (messages: Record<string, string>): string[] => Object.keys(messages).filter(key => !pluralCategory.test(key)).sort();
		const bases = (messages: Record<string, string>): string[] => [...new Set(Object.keys(messages)
			.filter(key => pluralCategory.test(key)).map(key => key.replace(pluralCategory, "")))].sort();
		expect(plain(ru)).toEqual(plain(en));
		expect(bases(ru)).toEqual(bases(en));
	});

	test("have every message, in every form the language has", () => {
		for (const messages of [en, ru]) {
			for (const [key, message] of Object.entries(messages)) expect(message.trim(), key).not.toBe("");
		}
		// An integer in English is one or other; in Russian one, few, many, or other.
		for (const key of Object.keys(en).filter(key => pluralCategory.test(key))) {
			expect(key).toMatch(/\.(one|other)$/);
		}
		for (const key of Object.keys(ru).filter(key => pluralCategory.test(key))) {
			expect(key).toMatch(/\.(one|few|many|other)$/);
		}
	});

	test("ask for the same parameters", () => {
		for (const [key, message] of Object.entries(en)) {
			// The forms of a plural are compared by base: each asks for its own.
			if (pluralCategory.test(key)) continue;
			expect(parametersOf(ru[key]!), key).toEqual(parametersOf(message));
		}
		for (const key of Object.keys(ru).filter(key => pluralCategory.test(key))) {
			expect(parametersOf(ru[key]!), key).toContain("count");
		}
	});
});

describe("the plural", () => {
	test("counts in English with one and other", () => {
		useLocale("en");
		expect([1].map(count => plural("groups.delete.entries", count))).toEqual(["1 entry"]);
		expect([0, 2, 5, 11, 12, 14, 21, 22, 25, 101, 111].map(count => plural("groups.delete.entries", count)))
			.toEqual(["0 entries", "2 entries", "5 entries", "11 entries", "12 entries", "14 entries", "21 entries", "22 entries", "25 entries", "101 entries", "111 entries"]);
	});

	test("counts in Russian the way the language counts", () => {
		useLocale("ru");
		const entries = (count: number): string => plural("groups.delete.entries", count);
		// One: 1, 21, 101. A few: 2, 22. Many: 0, 5, 11, 12, 14, 25, 111.
		expect([1, 21, 101].map(entries)).toEqual(["1 запись", "21 запись", "101 запись"]);
		expect([2, 22].map(entries)).toEqual(["2 записи", "22 записи"]);
		expect([0, 5, 11, 12, 14, 25, 111].map(entries))
			.toEqual(["0 записей", "5 записей", "11 записей", "12 записей", "14 записей", "25 записей", "111 записей"]);
		expect(plural("sounds.adding", 21)).toBe("Добавление 21 звука");
	});

	test("takes the other parameters too", () => {
		useLocale("en");
		// A message of its own for the test: a base with a parameter besides the count.
		const translator = new Translator("en", { ...en, "x.files.one": "{count} file of {folder}", "x.files.other": "{count} files of {folder}" }, en);
		expect(translator.plural("x.files" as never, 3, { folder: "Sounds" })).toBe("3 files of Sounds");
	});
});

describe("a message with parameters", () => {
	test("replaces each parameter once, and never reads what it inserted again", () => {
		useLocale("en");
		// The name is the user's own text: braces and markup in it stay the text they typed.
		const message = t("groups.delete.confirm", { name: "{entries} <b>&Co</b>", entries: "<i>{name}</i>" });
		expect(message).toBe('Delete the group {entries} <b>&Co</b> and remove its <i>{name}</i> from the soundboard? The audio files on disk will not be deleted.');
		// `{{...}}` is literal text, and a parameter that was not given stays as it is.
		const translator = new Translator("en", { ...en, "x": "{{count}} | {count} | {missing} | {{name}}" }, en);
		expect(translator.t("x" as MessageKey, { count: 5 })).toBe("{{count}} | 5 | {missing} | {{name}}");
		expect(translator.t("x" as MessageKey)).toBe("{{count}} | {count} | {missing} | {{name}}");
	});

	test("builds the message out of nodes, each in its place", () => {
		useLocale("en");
		const name = document.createElement("b");
		name.textContent = "Reactions";
		const fragment = tDom("groups.delete.confirm", { name, entries: "4 entries" });
		const host = document.createElement("p");
		host.append(fragment);
		expect(host.innerHTML).toBe("Delete the group <b>Reactions</b> and remove its 4 entries from the soundboard? The audio files on disk will not be deleted.");
		// The node is copied: a message may name the same parameter twice.
		const twice = tDom("settings.zoom.hint", { ctrl: name, plus: name, minus: name, zero: name });
		expect([...twice.childNodes].filter(node => node.nodeName === "B")).toHaveLength(5);
		expect(name.isConnected).toBe(false);
	});
});

describe("what is missing", () => {
	test("is said in English, and as the key itself when English lacks it too", () => {
		const translator = new Translator("ru", { ...ru, "about.feedback": "", "sound.add": "" }, { ...en, "sound.add": "" });
		expect(translator.message("about.feedback" as MessageKey)).toBe(en["about.feedback"]);
		expect(translator.message("sound.add" as MessageKey)).toBe("sound.add");
		expect(translator.t("keys.none")).toBe("Не назначено");
	});

	test("is counted the English way when the language lacks the form", () => {
		// A form the language has is used for the counts it has no form of its own for.
		const spare = new Translator("ru", { ...ru, "groups.delete.entries.few": "" }, en);
		expect(spare.plural("groups.delete.entries", 2)).toBe("2 записи");
		expect(spare.plural("groups.delete.entries", 1)).toBe("1 запись");
		// A plural the language does not have at all is counted the English way: 21 is "one" in
		// English, and 5 and 2 are both "other".
		const without = new Translator("ru", Object.fromEntries(Object.entries(ru).filter(([key]) => !key.startsWith("groups.delete.entries"))), en);
		expect([21, 1, 5, 2].map(count => without.plural("groups.delete.entries", count)))
			.toEqual(["21 entry", "1 entry", "5 entries", "2 entries"]);
	});
});

describe("the active language", () => {
	test("changes for everything at once, and only when it changes", () => {
		expect(getLocale()).toBe("en");
		const changes: string[] = [];
		const handler = (locale: string): void => { changes.push(locale); };
		languageChanged.addHandler(handler);

		expect(useLocale("ru")).toBe(true);
		expect(document.documentElement.lang).toBe("ru");
		expect(t("common.save")).toBe("Сохранить");
		// The same language, the same dictionary: nothing happens.
		expect(useLocale("ru")).toBe(false);
		// The same language, another dictionary (a language pack): everything is told.
		expect(useLocale("ru", { ...ru, "common.save": "Записать" })).toBe(true);
		expect(t("common.save")).toBe("Записать");
		expect(changes).toEqual(["ru", "ru"]);
		languageChanged.removeHandler(handler);
	});

	test("follows the dictionary of the backend, and only a revision that is not older", () => {
		const snapshot = (revision: number, locale: "en" | "ru", title: string) => ({
			revision, requestedLocale: locale, locale, languages: [{ locale: "en", name: "English" }, { locale: "ru", name: "Русский" }],
			messages: { ...(locale === "ru" ? ru : en), "sounds.title": title }, diagnostics: [],
		});
		expect(applyLocalization(snapshot(7, "ru", "Звуки [{count}]"))).toBe(true);
		expect(t("sounds.title", { count: 4 })).toBe("Звуки [4]");
		// An older snapshot is ignored: the catalog did not go back.
		expect(applyLocalization(snapshot(6, "en", "Sounds [{count}]"))).toBe(false);
		expect(getLocale()).toBe("ru");
		expect(applyLocalization(snapshot(8, "en", "Sounds [{count}]"))).toBe(true);
		expect(t("sounds.title", { count: 4 })).toBe("Sounds [4]");
	});

	test("is English for a language the interface cannot show", () => {
		expect(applyLocalization({ requestedLocale: "de", locale: "de", languages: [], messages: { common: "Haupt" }, diagnostics: [] })).toBe(true);
		expect(getLocale()).toBe("en");
		expect(t("common.save")).toBe("Save");
	});
});

describe("the translator", () => {
	test("is built on the built-in catalogs, or on a dictionary of its own", () => {
		expect(createTranslator("ru").t("common.cancel")).toBe("Отмена");
		expect(createTranslator("en", { ...en, "common.cancel": "Never mind" }).t("common.cancel")).toBe("Never mind");
		// What a language lacks is read in English, with the English category of a plural.
		const spare = createTranslator("ru", { "common.cancel": "Отмена" });
		expect(spare.t("common.save")).toBe("Save");
		expect(spare.plural("groups.delete.entries", 5)).toBe("5 entries");
	});
});
