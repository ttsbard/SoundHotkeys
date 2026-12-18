/**
 * The gates of a deletion (`docs/roadmaps/05-ui.md` §1): the × of a group row, the card
 * menu and the sound editor all ask one question that names the sound and the group it
 * is deleted from, a cancel or an Escape leaves the library untouched, and a confirmation
 * deletes only the record the uuid names — same-named ones included, nested groups too.
 *
 * The tests share one library and delete as they go: every test says which composition
 * it starts from, and the deletions are the last acts of the file. The audio file on
 * disk is never deleted: the question says so, and the mock deletes the record alone,
 * as the backend does.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test } from "vitest";
import {
	all, byText, click, mountApp, one, settle, type MockSeedSoundboard, type MockTransport,
} from "./helpers/app";
import { IBaseData, ISoundData } from "../src/shared/models/dataInterfaces";
let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp({ soundboards: [library] });
});

afterAll(async () => {
	await app.stop();
});

beforeEach(() => {
	app.clearHistory();
});

/** The library the tests work on: two same-named sounds, one in a group and one not,
 * and a group inside a group. */
const library: MockSeedSoundboard = {
	name: "Stage", uuid: "board-stage", children: [
		{ sound: "Echo", uuid: "echo-root" },
		{
			group: "Bells", uuid: "g-bells", mode: "combine", children: [
				{ sound: "Echo", uuid: "echo-bells" },
				{ sound: "Chime", uuid: "chime" },
				{ group: "Deep", uuid: "g-deep", children: [{ sound: "Ding", uuid: "ding" }] },
			],
		},
	],
};

/** The uuids of the current composition of a container, as the backend holds them now. */
const uuidsOf = async (uuid: string): Promise<string[]> =>
	(await window.actions.getContainerItems(uuid)).map(item => item.data.uuid);

/** The card by the record it shows. */
const findCard = (uuid: string, root: ParentNode = document): HTMLElement | undefined =>
	all<HTMLElement & { playable: IBaseData }>("ms-sound", root)
		.find(item => item.playable.uuid === uuid);

/** The group row by the name it shows. */
const rowOf = (name: string): HTMLElement => all<HTMLElement>("ms-soundlist ms-grouprow")
	.find(row => row.querySelector(".group-name")?.textContent === name)!;

/** The body of the group row, opened when it is still closed. */
const expandedBodyOf = async (name: string): Promise<HTMLElement> => {
	const row = rowOf(name);
	const body = one<HTMLElement>(".group-body", row);
	if (body.hasAttribute("hidden")) {
		click(row.querySelector("button.toggle"));
		await settle();
	}
	return body;
};

/** The × of a child row. */
const removeButtonOf = (body: HTMLElement, uuid: string): HTMLButtonElement =>
	all<HTMLElement>(":scope > .child-row", body)
		.find(child => child.dataset.uuid === uuid)!
		.querySelector("button.child-remove") as HTMLButtonElement;

/** The question the gate asks, as one line of text. */
const questionText = (): string => one("ms-confirmmodal .modal-body p").textContent?.trim() ?? "";

/** The command of an open card menu by what it says: the icon of the item is not the label. */
const cardMenuItem = (menu: Element, label: string): HTMLButtonElement =>
	all<HTMLButtonElement>("button", menu)
		.find(candidate => candidate.querySelector("span")?.textContent === label)!;

/** The names the question carries, in the order they are asked about. */
const questionNames = (): string[] =>
	all("b", one("ms-confirmmodal .modal-body p")).map(name => name.textContent);

/** The dialog is gone once its closing animation is over, 300 ms at most. */
const waitGone = async (selector: string): Promise<void> => {
	await new Promise(resolve => setTimeout(resolve, 350));
	expect(document.querySelector(selector)).toBeNull();
};

const confirmDeletion = async (): Promise<void> => {
	click(byText<HTMLButtonElement>("button", "Delete", one("ms-confirmmodal")));
	await waitGone("ms-confirmmodal");
};

const cancelDeletion = async (): Promise<void> => {
	click(byText<HTMLButtonElement>("button", "Cancel", one("ms-confirmmodal")));
	await waitGone("ms-confirmmodal");
};

describe("the × of a group row", () => {
	test("asks with the sound and the group it is deleted from, and Escape changes nothing", async () => {
		const body = await expandedBodyOf("Bells");
		click(removeButtonOf(body, "echo-bells"));
		await settle();

		expect(one("ms-confirmmodal")).toBeDefined();
		expect(app.callsTo("deletePlayable")).toEqual([]);
		expect(questionText())
			.toBe("Delete the sound Echo from the group Bells? The audio file on disk will not be deleted.");
		expect(questionNames()).toEqual(["Echo", "Bells"]);

		document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true }));
		await waitGone("ms-confirmmodal");
		expect(app.callsTo("deletePlayable")).toEqual([]);
		expect(await uuidsOf("g-bells")).toEqual(["echo-bells", "chime", "g-deep"]);
	});

	test("keeps the composition and the order when it is cancelled", async () => {
		const body = await expandedBodyOf("Bells");
		click(removeButtonOf(body, "echo-bells"));
		await settle();
		await cancelDeletion();

		expect(app.callsTo("deletePlayable")).toEqual([]);
		expect(await uuidsOf("g-bells")).toEqual(["echo-bells", "chime", "g-deep"]);
		expect(await uuidsOf("board-stage")).toEqual(["echo-root", "g-bells"]);
	});

	test("queues no second question when the × is clicked twice", async () => {
		const body = await expandedBodyOf("Bells");
		click(removeButtonOf(body, "echo-bells"));
		click(removeButtonOf(body, "echo-bells"));
		await settle();

		expect(all("ms-confirmmodal")).toHaveLength(1);
		expect(app.callsTo("deletePlayable")).toEqual([]);
		await cancelDeletion();
		expect(app.callsTo("deletePlayable")).toEqual([]);
	});

	// The deletion of this test: the "Echo" inside the group. The same-named one stays.
	test("asks its own question after a cancel, and deletes the record the uuid names", async () => {
		const body = await expandedBodyOf("Bells");
		click(removeButtonOf(body, "echo-bells"));
		await settle();
		await cancelDeletion();

		click(removeButtonOf(body, "echo-bells"));
		await settle();
		expect(all("ms-confirmmodal")).toHaveLength(1);
		await confirmDeletion();

		expect(app.callsTo("deletePlayable")).toEqual([["echo-bells"]]);
		// The record the uuid named is gone; the same-named one and the rest are where they were.
		expect(await uuidsOf("g-bells")).toEqual(["chime", "g-deep"]);
		expect(await uuidsOf("board-stage")).toEqual(["echo-root", "g-bells"]);
		expect((await window.actions.getPlayable("echo-root"))?.data.name).toBe("Echo");
		// What a window created after this one hydrates from no longer holds the record.
		expect((await app.getInitialContent()).initialPlayables.map(item => item.data.uuid))
			.toEqual(["echo-root", "g-bells"]);
	});
});

describe("the × of a nested group", () => {
	// Starts from Bells = [chime, g-deep]: the deletion above went first.
	test("names the group and what it holds, and a confirmation takes the subtree", async () => {
		const body = await expandedBodyOf("Bells");
		click(removeButtonOf(body, "g-deep"));
		await settle();

		expect(questionText())
			.toBe("Delete the group Deep and remove its 1 entry from the soundboard? The audio files on disk will not be deleted.");
		await cancelDeletion();
		expect(app.callsTo("deletePlayable")).toEqual([]);
		expect(await uuidsOf("g-bells")).toEqual(["chime", "g-deep"]);

		click(removeButtonOf(body, "g-deep"));
		await settle();
		await confirmDeletion();
		expect(app.callsTo("deletePlayable")).toEqual([["g-deep"]]);
		expect(await uuidsOf("g-bells")).toEqual(["chime"]);
		expect(await uuidsOf("g-deep")).toEqual([]);
	});
});

describe("the card menu", () => {
	// The board shows cards for the sounds of the soundboard root only: a sound inside a
	// group is deleted by the × of its group row. This deletion is the last one.
	test("names the sound of a root card, and a confirmation deletes it", async () => {
		const echoCard = findCard("echo-root");
		expect(echoCard).toBeDefined();

		click(one("button.card-menu", echoCard!));
		await settle();
		click(cardMenuItem(one(".card-context-menu"), "Delete"));
		await settle();
		// The soundboard root is no group: the question speaks of the sound alone.
		expect(questionText())
			.toBe("Delete the sound Echo? The audio file on disk will not be deleted.");
		expect(questionNames()).toEqual(["Echo"]);
		await cancelDeletion();
		expect(app.callsTo("deletePlayable")).toEqual([]);
		expect(await uuidsOf("board-stage")).toEqual(["echo-root", "g-bells"]);

		click(one("button.card-menu", findCard("echo-root")!));
		await settle();
		click(cardMenuItem(one(".card-context-menu"), "Delete"));
		await settle();
		await confirmDeletion();
		expect(app.callsTo("deletePlayable")).toEqual([["echo-root"]]);
		expect(await uuidsOf("board-stage")).toEqual(["g-bells"]);
	});
});

describe("the editor of a sound", () => {
	// This deletion is the last one of the file.
	test("asks before it deletes, Escape answers the question alone, and a confirmation deletes", async () => {
		// A sound of its own: the deletion of the menu test left the board without a card to edit.
		const sound: ISoundData = { uuid: "added", name: "Fresh", volume: 1, keys: [], path: "C:\\Fresh.mp3", isGroup: false };
		await window.actions.addSounds([sound], "board-stage", false);
		await settle();
		const addedCard = findCard("added");
		expect(addedCard).toBeDefined();
		click(one("button.card-edit span", addedCard!));
		await settle();
		const editor = one("ms-soundmodal");

		click(byText<HTMLButtonElement>("button", "Delete", editor));
		await settle();
		expect(one("ms-confirmmodal")).toBeDefined();
		expect(questionText())
			.toBe("Delete the sound Fresh? The audio file on disk will not be deleted.");
		expect(questionNames()).toEqual(["Fresh"]);
		expect(app.callsTo("deletePlayable")).toEqual([]);

		// The first Escape answers the question: it closes alone, the editor stays.
		document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true }));
		await waitGone("ms-confirmmodal");
		expect(one("ms-soundmodal")).toBeDefined();
		expect(app.callsTo("deletePlayable")).toEqual([]);
		expect(await uuidsOf("board-stage")).toEqual(["g-bells", "added"]);

		// A confirmation deletes the sound and closes the editor with it.
		click(byText<HTMLButtonElement>("button", "Delete", editor));
		await settle();
		await confirmDeletion();
		await waitGone("ms-soundmodal");
		expect(app.callsTo("deletePlayable")).toEqual([["added"]]);
		expect(await uuidsOf("board-stage")).toEqual(["g-bells"]);
	});
});

describe("ungrouping a group", () => {
	test("from the group menu asks before ungrouping, and cancels", async () => {
		app.clearHistory();
		const row = all("ms-grouprow").find(el => el.textContent?.includes("Bells"))!;
		expect(row).toBeDefined();
		click(one("button.menu", row));
		await settle();
		click(byText<HTMLSpanElement>("button.group-context-menu-item span", "Ungroup", one(".group-context-menu")));
		await settle();

		expect(one("ms-confirmmodal")).toBeDefined();
		expect(questionText())
			.toBe("Ungroup Bells? Its sounds and nested groups will stay in the parent list.");
		expect(questionNames()).toEqual(["Bells"]);
		expect(app.callsTo("ungroupGroup")).toEqual([]);

		await cancelDeletion();
		expect(app.callsTo("ungroupGroup")).toEqual([]);
		expect(await uuidsOf("board-stage")).toEqual(["g-bells"]);
	});

	test("from the group editor asks before ungrouping, Escape keeps the editor, and confirm ungroups", async () => {
		const row = all("ms-grouprow").find(el => el.textContent?.includes("Bells"))!;
		expect(row).toBeDefined();
		click(one("button.menu", row));
		await settle();
		click(byText<HTMLSpanElement>("button.group-context-menu-item span", "Edit", one(".group-context-menu")));
		await settle();
		const editor = one("ms-groupmodal");

		app.clearHistory();
		click(byText<HTMLButtonElement>("button", "Ungroup", editor));
		await settle();
		expect(one("ms-confirmmodal")).toBeDefined();
		expect(questionText())
			.toBe("Ungroup Bells? Its sounds and nested groups will stay in the parent list.");
		expect(app.callsTo("ungroupGroup")).toEqual([]);

		document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true }));
		await waitGone("ms-confirmmodal");
		expect(one("ms-groupmodal")).toBeDefined();
		expect(app.callsTo("ungroupGroup")).toEqual([]);

		click(byText<HTMLButtonElement>("button", "Ungroup", editor));
		await settle();
		click(byText<HTMLButtonElement>("button", "Ungroup", one("ms-confirmmodal .modal-footer")));
		await waitGone("ms-confirmmodal");
		await waitGone("ms-groupmodal");
		expect(app.callsTo("ungroupGroup")).toEqual([["g-bells"]]);
	});
});
