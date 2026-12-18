/**
 * The titlebar: the window is dragged by a press that is not a command, the double click of
 * it does nothing — the window is never maximized from the titlebar — and the commands are
 * close and minimize only. The icon of the application says «About» and is wired in the
 * About tests.
 */

import { afterAll, beforeAll, describe, expect, test } from "vitest";
import { all, click, mountApp, one, type MockTransport } from "./helpers/app";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp();
});

afterAll(async () => {
	await app.stop();
});

const press = (target: EventTarget, detail = 1, button = 0): void => {
	target.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, detail, button }));
};
const dragged = (): number => app.callsTo("startWindowDrag").length;
/** The commands of the titlebar, without the icon of the application. */
const commands = (): HTMLElement[] => all<HTMLElement>("ms-titlebar button")
	.filter(button => button.id !== "logo");

describe("the titlebar", () => {
	test("a press drags the window: the transport is asked to start the native move", () => {
		app.clearHistory();
		// On the name of the application, and on what of the titlebar is its own.
		press(one("ms-titlebar span"));
		press(one("ms-titlebar"));
		expect(dragged()).toBe(2);
	});

	test("a double click does nothing: the window is not maximized from the titlebar", () => {
		app.clearHistory();
		press(one("ms-titlebar span"), 1);
		// The second press of a double click is what Tauri's drag region maximizes by; there
		// is no drag region for it to hear.
		press(one("ms-titlebar span"), 2);
		expect(document.querySelector("[data-tauri-drag-region]")).toBeNull();
		expect(dragged()).toBe(1);
	});

	test("a press on a command or on the icon never drags", () => {
		app.clearHistory();
		expect(commands()).toHaveLength(2);
		press(commands()[0]!);
		press(commands()[1]!);
		press(one("#logo"));
		expect(dragged()).toBe(0);
	});

	test("the commands are close and minimize, in the words of the interface", () => {
		expect(commands().map(button => button.getAttribute("aria-label")))
			.toEqual(["Close", "Minimize"]);
		// What they do is said where the pointer rests, in the same words.
		expect(commands().map(button => button.getAttribute("title")))
			.toEqual(["Close", "Minimize"]);
	});

	test("the commands can take the focus of the keyboard", () => {
		// No tab index keeps them away: a button without one is in the order of the document.
		for (const button of commands()) {
			expect(button.getAttribute("tabindex")).toBeNull();
			expect(button.tabIndex).toBe(0);
			button.focus();
			expect(document.activeElement).toBe(button);
		}
	});

	test("the × asks the backend, by the setting closeAction: it is no window API any more", () => {
		app.clearHistory();
		click(commands()[0]!);
		expect(app.callsTo("close")).toHaveLength(1);
		expect(app.callsTo("startWindowDrag")).toHaveLength(0);
	});
});
