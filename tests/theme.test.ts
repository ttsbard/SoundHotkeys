/**
 * The two themes (`05-ui.md` §6).
 *
 * What the window does with a theme is tested in `boot.test.ts` (applied at startup) and
 * `settings.test.ts` (previewed, reverted, followed). What is tested here is the palette
 * itself: jsdom does not resolve `var()` into a computed color, so the stylesheets are read
 * as text (`tests/nodeFs.d.ts`) and the rules are looked at directly.
 */

import { readFileSync } from "node:fs";
import { describe, expect, test } from "vitest";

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
