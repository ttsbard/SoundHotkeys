/**
 * The translator of the interface: two built-in languages, no framework
 * (`docs/roadmaps/004-localization.md` of the fork).
 *
 * The catalogs are the `locales/{en,ru}.json` files the Rust binary embeds as well. They are
 * bundled here so the interface can be built before the first round trip. The dictionary
 * the backend sends (`get_localization`) overrides the bundled messages it knows about.
 */

import englishCatalog from "../../locales/en.json";
import russianCatalog from "../../locales/ru.json";
import { Event, ExposedEvent } from "../shared/events";
import { Locale, locales } from "../shared/models/dataInterfaces";
import { RetryOptions, withRetry } from "../shared/retry";

export { locales };
export type { Locale };

export type PluralCategory = "zero" | "one" | "two" | "few" | "many" | "other";

type EnglishMessages = typeof englishCatalog.messages;
type RussianMessages = typeof russianCatalog.messages;

/** Every message the interface can show, by the key it has in the English catalog. */
export type MessageKey = keyof EnglishMessages;
/** The forms a plural message is stored under: `plural("groups.delete.entries", 3)` reads
 * `groups.delete.entries.many`. The base of a plural message is not a message of its own. */
type PluralForms<Catalog> = {
	[K in keyof Catalog & string]: K extends `${string}.${PluralCategory}` ? K : never;
}[keyof Catalog & string];
type PluralBases<Catalog> = {
	[K in PluralForms<Catalog>]: K extends `${infer Base}.${PluralCategory}` ? Base : never;
}[PluralForms<Catalog>];
export type PluralBase = PluralBases<EnglishMessages>;

// The Russian catalog names every English message, and nothing else: a key that is missing or
// that exists on one side only does not compile. A plural is compared by its base alone: its
// forms are the language's own (two in English, four in Russian).
type IsNever<T extends never> = T;
type _RussianCoversEnglish = IsNever<
	| Exclude<Exclude<MessageKey, keyof RussianMessages>, PluralForms<EnglishMessages>>
	| Exclude<PluralBase, PluralBases<RussianMessages>>>;
type _RussianHasNothingExtra = IsNever<
	| Exclude<Exclude<keyof RussianMessages, MessageKey>, PluralForms<RussianMessages>>
	| Exclude<PluralBases<RussianMessages>, PluralBase>>;

export type MessageParams = Record<string, string | number>;
/** Parameters that are inserted as they are: text, or a node built in code (a key cap). */
export type NodeParams = Record<string, string | number | Node>;

/** A named parameter is `{name}`. `{{...}}` is literal text and is never read as a parameter. */
const parameterPattern = /\{\{([^{}]*)\}\}|\{([A-Za-z_][A-Za-z0-9_]*)\}/g;

type MessageDictionary = Readonly<Record<string, string>>;

/** Whether the value is a message: an empty string counts as a missing one. */
function isMessage(value: unknown): value is string {
	return typeof value === "string" && value !== "";
}

function sameMessages(left: MessageDictionary, right: MessageDictionary): boolean {
	const leftKeys = Object.keys(left);
	const rightKeys = Object.keys(right);
	return leftKeys.length === rightKeys.length && leftKeys.every(key => left[key] === right[key]);
}

export function isLocale(value: unknown): value is Locale {
	return locales.includes(value as Locale);
}

export class Translator {
	private readonly pluralRules: Intl.PluralRules;
	/** A missing form is read from English with the English category. */
	private readonly englishPluralRules: Intl.PluralRules;

	constructor(
		readonly locale: Locale,
		readonly messages: MessageDictionary,
		readonly english: MessageDictionary,
	) {
		this.pluralRules = new Intl.PluralRules(locale);
		this.englishPluralRules = new Intl.PluralRules("en");
	}

	has(key: MessageKey): boolean {
		return isMessage(this.messages[key]) || isMessage(this.english[key]);
	}

	/** The message of the language, with its parameters still in place: in English when the
	 * language lacks it, and the key itself when it is missing everywhere. */
	message(key: MessageKey): string {
		const own = this.messages[key];
		if (isMessage(own)) return own;
		const fallback = this.english[key];
		if (isMessage(fallback)) return fallback;
		if (import.meta.env.DEV) console.warn(`Missing translation for "${key}" (${this.locale}).`);
		return key;
	}

	/** The message in the language of this translator. */
	t(key: MessageKey, params?: MessageParams): string {
		const template = this.message(key);
		return params ? this.interpolate(template, params) : template;
	}

	/** The form of a plural message that fits the count (`Intl.PluralRules` of the language).
	 * The count is available to the message as `{count}`. */
	plural(base: PluralBase, count: number, params?: MessageParams): string {
		const category = this.pluralRules.select(count);
		const withCount = { ...params, count };
		let template = this.form(base, category);
		if (template === undefined) {
			// The English fallback follows the English rules: 21 is "many" in Russian and "one" in English.
			const englishCategory = this.englishPluralRules.select(count);
			template = this.form(base, englishCategory) ?? this.form(base, "other");
		}
		if (template === undefined) {
			if (import.meta.env.DEV) console.warn(`Missing plural "${base}.${category}" (${this.locale}).`);
			return String(count);
		}
		return this.interpolate(template, withCount);
	}

	private form(base: PluralBase, category: PluralCategory): string | undefined {
		const key = `${base}.${category}` as MessageKey;
		const own = this.messages[key];
		if (isMessage(own)) return own;
		const fallback = this.english[key];
		return isMessage(fallback) ? fallback : undefined;
	}

	/** Replaces the parameters in one pass: what a parameter inserts is never read again, so a
	 * group named `{count}` stays the text the user typed. */
	private interpolate(template: string, params: MessageParams): string {
		return template.replace(parameterPattern, (match: string, _literal: string | undefined, name: string | undefined): string => {
			if (name === undefined || !Object.prototype.hasOwnProperty.call(params, name)) return match;
			return String(params[name]);
		});
	}
}

const bundledMessages: Record<Locale, MessageDictionary> = {
	en: englishCatalog.messages,
	ru: russianCatalog.messages,
};

/** The built-in languages, each under its native name: what the settings offer until the
 * backend said which languages it has. */
export const bundledLanguages: readonly LanguageInfo[] = [
	{ locale: "en", name: englishCatalog.name },
	{ locale: "ru", name: russianCatalog.name },
];

/** A translator on the built-in catalogs, or on the dictionary the backend sent. */
export function createTranslator(locale: Locale, messages?: MessageDictionary): Translator {
	return new Translator(locale, messages ?? bundledMessages[locale], englishCatalog.messages);
}

let active: Translator = createTranslator("en");

/** The language of the interface right now. */
export function getLocale(): Locale {
	return active.locale;
}

const _languageChanged = new Event<Locale>();
/** Raised after the language of the interface changed. Everything that shows a message
 * translates itself again. */
export const languageChanged: ExposedEvent<Locale> = _languageChanged.expose();

/** The message in the active language. */
export function t(key: MessageKey, params?: MessageParams): string {
	return active.t(key, params);
}

/** The plural form of the active language that fits the count. */
export function plural(base: PluralBase, count: number, params?: MessageParams): string {
	return active.plural(base, count, params);
}

/** Whether a translation exists for the key, in the active language or in English. */
export function hasMessage(key: MessageKey): boolean {
	return active.has(key);
}

/** Builds the message out of nodes in a single pass over it: the text of the message as text
 * nodes, the given node where it has a parameter. For messages with key caps, which a
 * translation must carry as a parameter and never as markup. */
export function tDom(key: MessageKey, params: NodeParams): DocumentFragment {
	const fragment = document.createDocumentFragment();
	const template = active.message(key);
	parameterPattern.lastIndex = 0;
	let cursor = 0;
	for (let match = parameterPattern.exec(template); match !== null; match = parameterPattern.exec(template)) {
		// `{{...}}` is literal text, and a parameter that was not given stays as it is.
		const name = match[2];
		if (name === undefined || !Object.prototype.hasOwnProperty.call(params, name)) continue;
		fragment.append(template.slice(cursor, match.index));
		const value = params[name];
		// What is inserted is never read again. A node is copied: a message may name the same
		// parameter more than once, and a node lives in one place only.
		fragment.append(value instanceof Node ? value.cloneNode(true) : document.createTextNode(String(value)));
		cursor = match.index + match[0].length;
	}
	fragment.append(template.slice(cursor));
	return fragment;
}

/** Makes a language the active one. Nothing happens when it already is, with the same
 * dictionary; otherwise the document language is set, the static markup is translated and
 * `languageChanged` is raised. */
export function useLocale(locale: Locale, messages?: MessageDictionary): boolean {
	const dictionary = messages ?? bundledMessages[locale];
	if (locale === active.locale && sameMessages(dictionary, active.messages)) return false;
	active = createTranslator(locale, dictionary);
	document.documentElement.lang = locale;
	applyStaticTranslations();
	_languageChanged.raise(locale);
	return true;
}

/** Calls `handler` now, and again whenever the language changes. The returned function stops
 * that, which an element does when it is disconnected. */
export function bindLanguage(handler: () => void): () => void {
	handler();
	_languageChanged.addHandler(handler);
	return () => _languageChanged.removeHandler(handler);
}

//#region Static markup

const staticAttributes = {
	"data-i18n": (element: HTMLElement, message: string) => { element.textContent = message; },
	"data-i18n-title": (element: HTMLElement, message: string) => { element.title = message; },
	"data-i18n-aria-label": (element: HTMLElement, message: string) => { element.setAttribute("aria-label", message); },
	"data-i18n-placeholder": (element: HTMLElement, message: string) => { element.setAttribute("placeholder", message); },
} as const;

/** Translates the elements that carry their message key in a `data-i18n*` attribute. Runs for
 * the whole document whenever the language changes. */
export function applyStaticTranslations(root: ParentNode = document): void {
	for (const [attribute, apply] of Object.entries(staticAttributes)) {
		for (const element of root.querySelectorAll<HTMLElement>(`[${attribute}]`)) {
			apply(element, t(element.getAttribute(attribute) as MessageKey));
		}
	}
}

//#endregion

//#region Hydration

export interface LanguageInfo {
	locale: string;
	name: string;
}

/** What the `get_localization` command returns: the dictionary of the saved language, English
 * filling in what it lacks, with the languages the backend can offer. */
export interface LocalizationSnapshot {
	/** Grows with every change of the backend's catalog; an older snapshot is ignored. */
	revision?: number;
	requestedLocale: string;
	/** The language that is in effect: the requested one, or English when it is not available. */
	locale: string;
	languages: LanguageInfo[];
	messages: Record<string, string>;
	diagnostics: string[];
}

function isStringRecord(value: unknown): value is Record<string, string> {
	return typeof value === "object" && value !== null && Object.values(value).every(entry => typeof entry === "string");
}

export function isLocalizationSnapshot(value: unknown): value is LocalizationSnapshot {
	if (typeof value !== "object" || value === null) return false;
	const snapshot = value as Record<string, unknown>;
	return typeof snapshot.requestedLocale === "string"
		&& typeof snapshot.locale === "string"
		&& Array.isArray(snapshot.languages)
		&& snapshot.languages.every(language => typeof language === "object" && language !== null
			&& typeof (language as Record<string, unknown>).locale === "string"
			&& typeof (language as Record<string, unknown>).name === "string")
		&& isStringRecord(snapshot.messages)
		&& Array.isArray(snapshot.diagnostics);
}

let latestRevision = -1;

/** Makes the dictionary of a snapshot the active one. Returns false when the snapshot is older
 * than the one in use. A snapshot that names a language the interface cannot show is applied
 * in English. */
export function applyLocalization(snapshot: LocalizationSnapshot): boolean {
	if (snapshot.revision !== undefined && snapshot.revision < latestRevision) return false;
	if (snapshot.revision !== undefined) latestRevision = snapshot.revision;
	const locale = isLocale(snapshot.locale) ? snapshot.locale : "en";
	// The webview can be newer than the running executable. Keep new strings in the selected language.
	return useLocale(locale, { ...bundledMessages[locale], ...snapshot.messages });
}

/** What the `get_localization` command is asked with. */
export type HydrationOptions = RetryOptions & {
	/** The language whose built-in catalogs are used when the backend never answers. */
	fallbackLocale?: Locale;
};

/**
 * Gets the dictionary from the backend and makes it the active one, with retries: a hidden
 * window can finish loading a few milliseconds before the setup callback registered the
 * localization service (the startup race `app-tts-v2` retries the same way), and the window
 * must not stay in English for the whole session because of it.
 *
 * Returns false when the backend never answered or answered nonsense; the built-in catalogs of
 * `fallbackLocale` are then what the interface uses.
 */
export async function hydrateLocalization(
	getSnapshot: () => Promise<unknown>,
	options: HydrationOptions = {},
): Promise<boolean> {
	const fallback = (): false => {
		useLocale(options.fallbackLocale ?? "en");
		return false;
	};

	let snapshot: unknown;
	try {
		snapshot = await withRetry(getSnapshot, options);
	} catch (error) {
		console.warn("Localization service is unavailable, using the built-in catalogs.", error);
		return fallback();
	}
	if (!isLocalizationSnapshot(snapshot)) {
		console.warn("Localization service returned an invalid response, using the built-in catalogs.", snapshot);
		return fallback();
	}
	return applyLocalization(snapshot);
}

//#endregion
