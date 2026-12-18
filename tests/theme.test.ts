/**
 * The two themes (`05-ui.md` §6).
 *
 * What the window does with a theme is tested in `boot.test.ts` (applied at startup) and in
 * `settings.test.ts` and `settingsTheme.test.ts` (picked, followed, put back). What is tested
 * here is the list that shows it, wherever the list is when it is filled or selected, and the
 * palette itself: jsdom does not resolve `var()` into a computed color, so the stylesheets are
 * read as text (`tests/nodeFs.d.ts`) and the rules are looked at directly.
 */

import { readFileSync } from "node:fs";
import { describe, expect, test } from "vitest";
import { themes, type Theme } from "../src/shared/models/dataInterfaces";
import { Dropdown } from "../src/renderer/elements";
import { DropDownItem } from "../src/renderer/elements/dropdown";

const read = (file: string): string => readFileSync(`src/res/css/${file}`, "utf8");
const varsCss = read("vars.css");

/** The body of the rule that begins with `selector` (a `{` after it ends the rule). */
function ruleOf(css: string, selector: string): string {
	const at = css.indexOf(selector);
	expect(at, `no rule starts with "${selector}"`).toBeGreaterThanOrEqual(0);
	const open = css.indexOf("{", at);
	const close = css.indexOf("}", open);
	return css.slice(open + 1, close);
}

/** Every custom property the block defines, in the order it defines them. */
function variablesOf(block: string): string[] {
	return [...block.matchAll(/--color-[a-z-]+(?=\s*:)/g)].map(match => match[0]);
}

describe("the palette", () => {
	test("the light palette redefines every color the dark palette defines", () => {
		const dark = variablesOf(ruleOf(varsCss, ":root"));
		const light = variablesOf(ruleOf(varsCss, ':root[data-theme="light"]'));
		expect(light.sort()).toEqual([...dark].sort());
		// Nothing is left with a dark-theme value: the light text is dark, the link is dark
		// enough for its outline to be seen on a light panel.
		const lightBlock = ruleOf(varsCss, ':root[data-theme="light"]');
		expect(lightBlock).toContain("--color-white: #242428");
		expect(lightBlock).toContain("--color-link: #0277bd");
		// The accents keep their depth: what sits on them stays light in both themes.
		expect(ruleOf(varsCss, ":root")).toContain("--color-on-accent: #b3b3b8");
		expect(lightBlock).toContain("--color-on-accent: #ffffff");
	});
});

describe("what sits on an accent keeps its color in both themes", () => {
	test("the rules that draw on red or green go by --color-on-accent", () => {
		expect(ruleOf(read("Modal.css"), ".modal-footer .button-warn")).toContain("var(--color-on-accent)");
		expect(ruleOf(read("IconButton.css"), "ms-iconbutton.red")).toContain("var(--color-on-accent)");
		expect(ruleOf(read("IconButton.css"), "ms-iconbutton.hover")).toContain("var(--color-on-accent)");
		expect(ruleOf(read("KeyRecorder.css"), ".keyrecorder-indicator {")).toContain("var(--color-on-accent)");
		expect(ruleOf(read("Titlebar.css"), "ms-titlebar button.red:hover")).toContain("var(--color-on-accent)");
		expect(ruleOf(read("SoundboardList.css"), ".sidebar-quit-button:hover")).toContain("var(--color-on-accent)");
		expect(read("GroupRow.css")).toContain("var(--color-on-accent)");
		expect(read("draggableHint.css")).toContain("var(--color-on-accent)");
	});

	test("the colors that used to be fixed go by the palette", () => {
		// The veil over the window while files are dragged in, and the sheen of the tutorial,
		// are no longer painted with a dark-theme color of their own.
		expect(ruleOf(read("main.css"), "#filedragoverlay")).toContain("var(--color-scrim)");
		expect(ruleOf(read("main.css"), "@keyframes shine")).toContain("var(--color-sheen)");
		// The text of the dialogs follows the palette in the light theme.
		expect(read("Modal.css")).toContain(':root[data-theme="light"] .modal-window');
	});
});

/**
 * The list of the themes, as the settings form builds it (`fillThemes`): the two themes, said
 * in the language of the interface.
 */
const words: Record<Theme, { en: string, ru: string }> = {
	dark: { en: "Dark", ru: "Тёмная" },
	light: { en: "Light", ru: "Светлая" },
};
const themeItems = (language: "en" | "ru"): DropDownItem[] =>
	themes.map(theme => new DropDownItem(words[theme][language], theme));
function themeList(): Dropdown {
	const dropdown = new Dropdown();
	dropdown.addItems(...themeItems("en"));
	return dropdown;
}

/** What a list shows, read from its DOM: what the closed list says, the items highlighted in
 * it, and what each item says. */
function shownBy(dropdown: Dropdown): { text: string | undefined, highlighted: string[], items: string[] } {
	return {
		text: dropdown.querySelector(".dropdown-text")?.textContent,
		highlighted: [...dropdown.querySelectorAll<DropDownItem>("ms-dropdownitem.selected")].map(item => item.value as string),
		items: [...dropdown.querySelectorAll("ms-dropdownitem")].map(item => item.textContent ?? ""),
	};
}

describe("the list of the themes, wherever it is when it is filled or selected", () => {
	test("says a selection made before it was ever in the document once it is", () => {
		// The way a form builds its lists: into a part of it that is not in the document yet.
		const host = document.createElement("div");
		const dropdown = themeList();
		host.append(dropdown);
		dropdown.selectItemWithValue("light");
		expect(dropdown.selectedItem?.value).toBe("light");

		document.body.append(host);
		expect(shownBy(dropdown)).toEqual({ text: "Light", highlighted: ["light"], items: ["Dark", "Light"] });
		host.remove();
	});

	test("selected again while it is out of the document says so there, and once it is back", () => {
		const dropdown = new Dropdown();
		document.body.append(dropdown);
		dropdown.addItems(...themeItems("en"));
		dropdown.selectItemWithValue("dark");
		expect(shownBy(dropdown).text).toBe("Dark");

		dropdown.remove();
		dropdown.selectItemWithValue("light");
		// Out of the document, the closed list says what is selected all the same: the value
		// and the highlight moved, and the text moved with them.
		expect(shownBy(dropdown)).toEqual({ text: "Light", highlighted: ["light"], items: ["Dark", "Light"] });

		document.body.append(dropdown);
		// Back in the document, nothing is unsaid and nothing is said twice.
		expect(shownBy(dropdown)).toEqual({ text: "Light", highlighted: ["light"], items: ["Dark", "Light"] });
		dropdown.remove();
	});

	test("rebuilt in another language while it is out of the document says the choice in it", () => {
		const dropdown = new Dropdown();
		document.body.append(dropdown);
		dropdown.addItems(...themeItems("en"));
		dropdown.selectItemWithValue("light");
		dropdown.remove();
		// What the form does over a change of language (`updateTexts`), for a form that is not
		// in the document at that moment: the choice is kept, said in the new language.
		dropdown.clearItems();
		dropdown.addItems(...themeItems("ru"));
		dropdown.selectItemWithValue("light");

		document.body.append(dropdown);
		expect(shownBy(dropdown)).toEqual({ text: "Светлая", highlighted: ["light"], items: ["Тёмная", "Светлая"] });
		dropdown.remove();
	});

	test("emptied while it is out of the document asks to select, and nothing is highlighted", () => {
		const dropdown = new Dropdown();
		document.body.append(dropdown);
		dropdown.addItems(...themeItems("en"));
		dropdown.selectItemWithValue("dark");
		dropdown.remove();
		expect(() => dropdown.clearItems()).not.toThrow();
		expect(dropdown.selectedItem).toBeNull();

		document.body.append(dropdown);
		expect(shownBy(dropdown)).toEqual({ text: "Select…", highlighted: [], items: [] });
		dropdown.remove();
	});

	test("emptied before it was ever in the document does not throw, and asks to select once it is", () => {
		// Nothing is built yet: there is no text to write to.
		const dropdown = themeList();
		dropdown.selectItemWithValue("dark");
		expect(() => dropdown.clearItems()).not.toThrow();
		expect(dropdown.selectedItem).toBeNull();

		document.body.append(dropdown);
		expect(shownBy(dropdown)).toEqual({ text: "Select…", highlighted: [], items: [] });
		dropdown.remove();
	});
});
