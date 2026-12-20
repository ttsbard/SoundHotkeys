/**
 * The card of a sound: its commands are visible before the
 * first click, every one of them asks exactly one thing of the backend, and a drag or a
 * closed menu leaves the card as it was. The editor opens from the title and the shortcut,
 * never a recording; the switch plays and stops; the menu gathers the rest.
 *
 * The tests share one library: what a card changes (a duplicate, a move, a deletion) is
 * done by the last tests, so nothing disappears under the feet of the ones before.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test } from "vitest";
import { readFileSync } from "node:fs";
import {
	all, byText, click, mountApp, one, playSound, raise, settle, soundItem, textOf,
	type MockTransport,
} from "./helpers/app";
// Vitest hands CSS imports out as empty modules, so the rules of the card are read from
// the file (from the repository root, where the test command runs): the test of the
// layout brings them to the document itself.
const playableCss = readFileSync("src/res/css/playable.css", "utf8");

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp();
});

afterAll(async () => {
	await app.stop();
});

beforeEach(() => {
	// Nothing of the test before is left playing, and nothing of it is in the way of a count.
	window.actions.stopAll();
	app.clearHistory();
});

/** The command of an open card menu by what it says: the icon of the item is not the label. */
const cardMenuItem = (menu: Element, label: string): HTMLButtonElement => {
	const item = all<HTMLButtonElement>("button", menu)
		.find(candidate => candidate.querySelector("span")?.textContent === label);
	if (!item) throw new Error(`The card menu has no "${label}".`);
	return item;
};
/** The destination of the move dialog by its name, the way the menu items are found. */
const moveDestination = (dialog: Element, name: string): HTMLButtonElement => {
	const item = all<HTMLButtonElement>(".card-move-list button", dialog)
		.find(candidate => candidate.querySelector("span")?.textContent === name);
	if (!item) throw new Error(`The move dialog has no "${name}".`);
	return item;
};
const menuLabels = (menu: Element): Array<string | undefined> =>
	all<HTMLButtonElement>("button", menu).map(item => item.querySelector("span")?.textContent);
/** Opens the card menu from the ⋮ button and waits until the backend has answered. */
const menuOf = async (card: HTMLElement): Promise<HTMLElement> => {
	click(one("button.card-menu", card));
	await settle();
	return one(".card-context-menu");
};
const closeMenuWithEscape = (): void => {
	document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
};
/** The editor is gone once its closing animation is over, 300 ms at most. */
const waitGone = async (selector: string): Promise<void> => {
	await new Promise(resolve => setTimeout(resolve, 350));
	expect(document.querySelector(selector)).toBeNull();
};
const closeEditor = async (): Promise<void> => {
	click(byText<HTMLButtonElement>("button", "Close", one("ms-soundmodal")));
	await waitGone("ms-soundmodal");
};

describe("the card of a sound", () => {
	test("opens its editor from the title and from the shortcut, reads shortcut status without recording", async () => {
		const card = soundItem("Applause");
		app.clearHistory();
		click(one("button.card-edit span", card));
		await settle();
		expect(one("ms-soundmodal")).toBeDefined();
		expect(app.calls.map(call => call.name)).toEqual(["getPlayable", "getSettings", "getUnavailableHotkeys"]);
		expect(app.callsTo("play")).toEqual([]);
		expect(app.callsTo("startKeyRecordingSession")).toEqual([]);
		await closeEditor();

		// The shortcut is plain text: the same editor opens, and nothing starts to record.
		app.clearHistory();
		click(one(".desc", card));
		await settle();
		expect(one("ms-soundmodal")).toBeDefined();
		expect(app.calls.map(call => call.name)).toEqual(["getPlayable", "getSettings", "getUnavailableHotkeys"]);
		await closeEditor();
	});

	test("lays its commands out in one row and needs no pencil to say the editor opens", () => {
		// jsdom does not fetch the stylesheet of the page: the rules that lay the card out
		// are handed to the document here, and the computed styles say which rule has won.
		const style = document.createElement("style");
		style.textContent = playableCss;
		document.head.append(style);
		try {
			const card = soundItem("Applause");
			const root = one(".root", card);
			// The row: the switch, the editable area, the menu at the right edge.
			expect([...root.children].map(child => child.className)).toEqual(["play-toggle", "card-edit", "card-menu"]);
			expect(root.querySelector(".card-edit-pencil")).toBeNull();

			// The general rule of the commands holds for the switch and the menu: they never
			// squeeze. The editable area is the one that grows into the row.
			const computed = (selector: string): CSSStyleDeclaration =>
				getComputedStyle(one(selector, root));
			expect(computed("button.card-edit").flexGrow).toBe("1");
			expect(computed("button.play-toggle").flexGrow).toBe("0");
			expect(computed("button.card-menu").flexGrow).toBe("0");
			// The shortcut keeps its size while the name is there to give way first.
			expect(computed(".desc").flexShrink).toBe("0.01");
			expect(computed(".desc").marginLeft).toBe("auto");

			// A combination too long for the card is cut short: its title says the whole of it.
			expect(one<HTMLElement>(".desc", card).title).toBe("F1");
			// An empty binding names no combination and carries no title.
			expect(one<HTMLElement>(".desc", soundItem("Laugh")).title).toBe("");
			expect(textOf(".desc", soundItem("Laugh"))).toBe("Not assigned");
		} finally {
			style.remove();
		}
	});

	test("plays and stops from its switch, whatever launched the sound", () => {
		const card = soundItem("Applause");
		const toggle = one("button.play-toggle", card);
		click(toggle);
		// One click, one launch.
		expect(app.callsTo("play")).toEqual([["s-applause"]]);
		// What plays is announced: the switch offers the stop now.
		expect(one(".root", card).classList.contains("playing")).toBe(true);
		expect(textOf("i", toggle)).toBe("stop");
		expect(toggle.getAttribute("aria-label")).toBe("Stop Applause");

		click(toggle);
		expect(app.callsTo("stop")).toEqual([["s-applause"]]);
		expect(one(".root", card).classList.contains("playing")).toBe(false);
		expect(textOf("i", toggle)).toBe("play_arrow");
		expect(toggle.getAttribute("aria-label")).toBe("Play Applause");

		// A hotkey launches the sound with no click of its own: the card follows all the same.
		app.clearHistory();
		raise("playing", ["board-default", "s-laugh"]);
		const laugh = soundItem("Laugh");
		expect(one(".root", laugh).classList.contains("playing")).toBe(true);
		expect(textOf("button.play-toggle i", laugh)).toBe("stop");
		expect(app.callsTo("play")).toEqual([]);
		raise("notPlaying", ["board-default", "s-laugh"]);
		expect(one(".root", laugh).classList.contains("playing")).toBe(false);
		expect(textOf("button.play-toggle i", laugh)).toBe("play_arrow");

		// The stop of everything resets every card, however many copies played.
		playSound("Drum roll");
		window.actions.stopAll();
		expect(all("ms-sound .root.playing")).toHaveLength(0);
		expect(textOf("button.play-toggle i", soundItem("Drum roll"))).toBe("play_arrow");
	});

	test("stops from the middle button", () => {
		soundItem("Laugh").dispatchEvent(new MouseEvent("auxclick", { button: 1, bubbles: true }));
		expect(app.callsTo("stop")).toEqual([["s-laugh"]]);
	});

	test("is opened by a right click as a menu with what the card can do", async () => {
		soundItem("Applause").dispatchEvent(
			new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 40, clientY: 60 }));
		await settle();
		const menu = one(".card-context-menu");
		expect(menu.classList.contains("group-context-menu")).toBe(true);
		expect(menuLabels(menu)).toEqual(["Edit", "Duplicate", "Move", "Show in Explorer", "Delete"]);

		// Escape closes the menu and hands the focus back to the card, and nothing was
		// played or edited on the way.
		closeMenuWithEscape();
		expect(document.querySelector(".card-context-menu")).toBeNull();
		expect(document.activeElement).toBe(one("button.card-edit", soundItem("Applause")));
		expect(app.callsTo("play")).toEqual([]);
		expect(document.querySelector("ms-soundmodal")).toBeNull();
	});

	test("has a ⋮ button whose menu closes on Escape and on a click outside of it", async () => {
		const card = soundItem("Applause");
		const menu = await menuOf(card);
		expect(menuLabels(menu)).toEqual(["Edit", "Duplicate", "Move", "Show in Explorer", "Delete"]);
		closeMenuWithEscape();
		expect(document.querySelector(".card-context-menu")).toBeNull();
		expect(document.activeElement).toBe(one("button.card-menu", card));

		click(one("button.card-menu", card));
		await settle();
		expect(one(".card-context-menu")).toBeDefined();
		document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
		expect(document.querySelector(".card-context-menu")).toBeNull();
		// A closed menu has done nothing.
		expect(app.callsTo("play")).toEqual([]);
		expect(document.querySelector("ms-soundmodal")).toBeNull();
	});

	test("shows a sound in the Explorer by the path the backend holds for it", async () => {
		const menu = await menuOf(soundItem("Applause"));
		click(cardMenuItem(menu, "Show in Explorer"));
		await settle();
		expect(app.callsTo("revealInExplorer")).toEqual([["C:\\SoundHotkeys\\Sounds\\Applause.mp3"]]);
	});

	test("lets a card of a linked soundboard be edited and found, but not changed", async () => {
		window.actions.setCurrentSoundboard("board-field");
		await settle();
		try {
			const menu = await menuOf(soundItem("Siren"));
			expect(menuLabels(menu)).toEqual(["Edit", "Show in Explorer"]);
			click(cardMenuItem(menu, "Show in Explorer"));
			await settle();
			expect(app.callsTo("revealInExplorer")).toEqual([["C:\\SoundHotkeys\\Sounds\\Siren.mp3"]]);
			expect(app.callsTo("copyOrMovePlayable")).toEqual([]);
			expect(app.callsTo("deletePlayable")).toEqual([]);
		} finally {
			window.actions.setCurrentSoundboard("board-default");
			await settle();
		}
	});

	test("gives the focus back to the card when its editor is closed", async () => {
		const card = soundItem("Laugh");
		click(one("button.card-edit", card));
		await settle();
		expect(one("ms-soundmodal")).toBeDefined();
		await closeEditor();
		expect(document.activeElement).toBe(one("button.card-edit", card));
	});

	test("duplicates into the same container, right after the original", async () => {
		const menu = await menuOf(soundItem("Drum roll"));
		click(cardMenuItem(menu, "Duplicate"));
		await settle();
		expect(app.callsTo("copyOrMovePlayable")).toEqual([["s-drum", "board-default", false, 3]]);
	});

	test("moves through the dialog of destinations, at the top of the one picked", async () => {
		const menu = await menuOf(soundItem("Applause"));
		click(cardMenuItem(menu, "Move"));
		await settle();
		// The board the sound is on now and the linked one are not offered as boards; the
		// groups of the current board are, for a move into a group is a move all the same.
		const dialog = one("ms-moveplayablemodal");
		expect(all(".card-move-list button span", dialog).map(span => span.textContent))
			.toEqual(["Reactions", "Tracks", "Greetings", "Empty"]);
		click(moveDestination(dialog, "Empty"));
		await waitGone("ms-moveplayablemodal");
		expect(app.callsTo("copyOrMovePlayable")).toEqual([["s-applause", "board-empty", true, 0]]);
	});

	test("deletes a sound after it is confirmed", async () => {
		const menu = await menuOf(soundItem("Fanfare"));
		click(cardMenuItem(menu, "Delete"));
		await settle();
		expect(one("ms-confirmmodal")).toBeDefined();
		expect(app.callsTo("deletePlayable")).toEqual([]);
		click(byText<HTMLButtonElement>("button", "Delete", one("ms-confirmmodal")));
		await waitGone("ms-confirmmodal");
		expect(app.callsTo("deletePlayable")).toEqual([["s-fanfare"]]);
	});

	// Last of all: the release of this drag is a drop, and it rearranges what is left.
	test("does not open the editor when a drag is let go", async () => {
		// jsdom has no geometry and no `elementsFromPoint`: the drop of the release lands
		// where the numbers put it, and the question "what is under the cursor" is answered
		// with nothing. What the test asks is narrower: does the release open the editor.
		document.elementsFromPoint = (): Element[] => [];
		const card = soundItem("Laugh");
		// A press on the card, a move past the drag threshold, a release elsewhere.
		card.dispatchEvent(new MouseEvent("mousedown", { button: 0, bubbles: true, clientX: 10, clientY: 10 }));
		document.dispatchEvent(new MouseEvent("mousemove", { clientX: 40, clientY: 30 }));
		// The ghost follows the cursor while the card keeps its place.
		expect(document.querySelector("body > ms-sound")).not.toBeNull();
		document.dispatchEvent(new MouseEvent("mouseup", { clientX: 40, clientY: 30 }));
		expect(document.querySelector("body > ms-sound")).toBeNull();

		// The release lands on the card as a click: the editor does not open.
		one("button.card-edit", card).dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(document.querySelector("ms-soundmodal")).toBeNull();
		expect(app.callsTo("getPlayable")).toEqual([]);
		expect(app.callsTo("play")).toEqual([]);
	});
});
