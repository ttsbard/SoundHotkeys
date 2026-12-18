/**
 * The editors of a sound, a group and a soundboard wait for the backend to take the change
 * before they close. When it refuses, the editor stays with the draft, says so, and the same
 * draft can be saved or removed again.
 */

import { afterAll, beforeAll, describe, expect, test, vi } from "vitest";
import { GroupModal, SoundboardModal } from "../src/renderer/modals";
import {
	all, byText, click, groupRows, mountApp, one, rowOf, settle, soundItem, textOf, typeInto,
	type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp();
});

afterAll(async () => {
	await app.stop();
});

const refused = { code: "library.saveFailed", message: "Library.json is locked by another process", retryable: true };
const gone = { code: "library.notFound", message: "No such playable", retryable: false };
const soundEditor = "ms-soundmodal";
const groupEditor = "ms-groupmodal";
const soundboardEditor = "ms-soundboardmodal";
const nameInput = (selector: string): HTMLInputElement => one<HTMLInputElement>(`${selector} ms-textfield input`);
const isOpen = (selector: string): boolean => document.querySelector(selector) !== null;
/** The command of an open card menu by what it says: the icon of the item is not the label. */
const cardMenuItem = (menu: Element, label: string): HTMLButtonElement => {
	const item = all<HTMLButtonElement>("button", menu)
		.find(candidate => candidate.querySelector("span")?.textContent === label);
	if (!item) throw new Error(`The card menu has no "${label}".`);
	return item;
};
/** Opens the editor of a sound the way the card of the sound does it. */
const openSoundEditor = async (name: string): Promise<void> => {
	soundItem(name).dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
	await settle();
	click(cardMenuItem(one(".card-context-menu"), "Edit"));
	await settle();
	expect(isOpen(soundEditor)).toBe(true);
};
/** The editor is removed once its closing animation is over, 300 ms at most. */
const isClosed = async (selector: string): Promise<boolean> => {
	await new Promise(resolve => setTimeout(resolve, 350));
	return !isOpen(selector);
};
const saveFailed = (): void => {
	expect(textOf("h1", one("ms-messagemodal"))).toBe("The library could not be saved.");
	expect(textOf(".modal-body p", one("ms-messagemodal"))).toBe("The library could not be saved.");
};
/** Leaves the message, which takes the answer of its only button, and waits until it is gone. */
const readMessage = async (): Promise<void> => {
	click(one("ms-messagemodal button"));
	expect(await isClosed("ms-messagemodal")).toBe(true);
};
const namesOf = async (uuid: string): Promise<string[]> =>
	(await window.actions.getContainerItems(uuid)).map(item => item.data.name);

describe("the editor of a sound", () => {
	test("stays with the draft when the change is refused, and closes once a retry is taken", async () => {
		app.clearHistory();
		await openSoundEditor("Laugh");

		typeInto(nameInput(soundEditor), "Laughing");
		app.failNext("editPlayable", refused);
		click(byText<HTMLButtonElement>("button", "Save", one(soundEditor)));
		await settle();

		// Open, with what was typed, and told why; nothing changed behind it.
		expect(isOpen(soundEditor)).toBe(true);
		expect(nameInput(soundEditor).value).toBe("Laughing");
		saveFailed();
		expect(await namesOf("board-default")).not.toContain("Laughing");
	await readMessage();


		// The same draft, a second try: the editor closes and the grid says the new name.
		click(byText<HTMLButtonElement>("button", "Save", one(soundEditor)));
		expect(await isClosed(soundEditor)).toBe(true);
		expect(app.callsTo("editPlayable")).toHaveLength(2);
		await settle();
		expect(soundItem("Laughing")).toBeDefined();
	});

	test("stays open when the removal is refused, and closes once a retry is taken", async () => {
		app.clearHistory();
		await openSoundEditor("Drum roll");
		app.failNext("deletePlayable", gone);
		click(byText<HTMLButtonElement>("button", "Delete", one(soundEditor)));
		await settle();
		// The deletion asks first: the confirmation goes through, and then the refusal is told.
		click(byText<HTMLButtonElement>("button", "Delete", one("ms-confirmmodal")));
		await settle();

		expect(isOpen(soundEditor)).toBe(true);
		expect(textOf(".modal-body p", one("ms-messagemodal"))).toBe("The item is no longer in the library.");
		expect(await namesOf("board-default")).toContain("Drum roll");
		await readMessage();
		await settle();

		click(byText<HTMLButtonElement>("button", "Delete", one(soundEditor)));
		await settle();
		click(byText<HTMLButtonElement>("button", "Delete", one("ms-confirmmodal")));
		expect(await isClosed(soundEditor)).toBe(true);
		expect(app.callsTo("deletePlayable")).toHaveLength(2);
		expect(await namesOf("board-default")).not.toContain("Drum roll");
	});
});

describe("the editor of a group", () => {
	test("stays with the draft when the change is refused, and closes once a retry is taken", async () => {
		app.clearHistory();
		const editor = new GroupModal();
		void editor.openForEdit("g-reactions");
		await settle();
		expect(isOpen(groupEditor)).toBe(true);

		typeInto(nameInput(groupEditor), "Reactions and replies");
		app.failNext("editPlayable", refused);
		click(byText<HTMLButtonElement>("button", "Save", one(groupEditor)));
		await settle();

		expect(isOpen(groupEditor)).toBe(true);
		expect(nameInput(groupEditor).value).toBe("Reactions and replies");
		saveFailed();
		expect(rowOf("Reactions")).toBeDefined();
		await readMessage();
		await settle();

		click(byText<HTMLButtonElement>("button", "Save", one(groupEditor)));
		expect(await isClosed(groupEditor)).toBe(true);
		expect(app.callsTo("editPlayable")).toHaveLength(2);
		await settle();
		expect(rowOf("Reactions and replies")).toBeDefined();
		expect(all(groupRows)).toHaveLength(3);
	});
});

describe("the editor of a soundboard", () => {
	const openField = async (name: string): Promise<void> => {
		byText<HTMLElement>("ms-soundboardlist ms-soundboard .title", name)
			.closest("ms-soundboard")!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
		await settle();
		expect(isOpen(soundboardEditor)).toBe(true);
	};

	/** Holds the next answers of `addSoundboard`, which still reach the library once let go. */
	const holdAdds = (): Array<() => void> => {
		const holders: Array<() => void> = [];
		const add = window.actions.addSoundboard.bind(window.actions);
		vi.spyOn(window.actions, "addSoundboard").mockImplementation(soundboard => new Promise<void>(resolve => {
			holders.push(() => { void add(soundboard).then(resolve); });
		}));
		return holders;
	};

	test("sends one soundboard however many times Save is clicked while the backend has not answered", async () => {
		vi.restoreAllMocks();
		app.clearHistory();
		const holders = holdAdds();
		const editor = new SoundboardModal();
		void editor.openForAdd();
		await settle();
		expect(isOpen(soundboardEditor)).toBe(true);
		const save = byText<HTMLButtonElement>("button", "Add", one(soundboardEditor));

		typeInto(nameInput(soundboardEditor), "Fresh");
		click(save);
		click(save);
		await settle();
		// Held until the backend answers.
		expect(holders).toHaveLength(1);
		expect(save.disabled).toBe(true);
		click(save);
		await settle();
		expect(holders).toHaveLength(1);

		holders[0]!();
		expect(await isClosed(soundboardEditor)).toBe(true);
		expect(window.actions.addSoundboard).toHaveBeenCalledTimes(1);
		expect((await window.actions.getSoundboards()).map(sb => sb.name)).toContain("Fresh");
		vi.restoreAllMocks();
	});

	test("lets the Save be taken again when the draft is not valid yet", async () => {
		vi.restoreAllMocks();
		app.clearHistory();
		const editor = new SoundboardModal();
		void editor.openForAdd();
		await settle();
		const save = byText<HTMLButtonElement>("button", "Add", one(soundboardEditor));

		// No name: the draft is refused, and the button is not left disabled.
		click(save);
		await settle();
		expect(isOpen(soundboardEditor)).toBe(true);
		expect(save.disabled).toBe(false);

		typeInto(nameInput(soundboardEditor), "Second");
		click(save);
		expect(await isClosed(soundboardEditor)).toBe(true);
		expect(app.callsTo("addSoundboard")).toHaveLength(1);
	});

	test("clears the linked folder of a soundboard when its field is emptied", async () => {
		app.clearHistory();
		await openField("Field");
		const folder = one<HTMLInputElement>(`${soundboardEditor} ms-fileselector input`);
		expect(folder.value).toBe("C:\\Sounds\\Field");

		folder.value = "";
		folder.dispatchEvent(new Event("change"));
		click(byText<HTMLButtonElement>("button", "Save", one(soundboardEditor)));
		expect(await isClosed(soundboardEditor)).toBe(true);

		expect((await window.actions.getSoundboards()).find(sb => sb.uuid === "board-field")?.linkedFolder).toBeNull();
	});

	test("stays with the draft when the change is refused, and closes once a retry is taken", async () => {
		app.clearHistory();
		await openField("Field");

		typeInto(nameInput(soundboardEditor), "Field recordings");
		app.failNext("editSoundboard", refused);
		click(byText<HTMLButtonElement>("button", "Save", one(soundboardEditor)));
		await settle();

		expect(isOpen(soundboardEditor)).toBe(true);
		expect(nameInput(soundboardEditor).value).toBe("Field recordings");
		saveFailed();
		expect((await window.actions.getSoundboards()).map(sb => sb.name)).not.toContain("Field recordings");
		await readMessage();
		await settle();

		click(byText<HTMLButtonElement>("button", "Save", one(soundboardEditor)));
		expect(await isClosed(soundboardEditor)).toBe(true);
		expect(app.callsTo("editSoundboard")).toHaveLength(2);
		await settle();
		expect(byText("ms-soundboardlist ms-soundboard .title", "Field recordings")).toBeDefined();
	});

	test("stays open when the removal is refused, and closes once a retry is taken", async () => {
		app.clearHistory();
		await openField("Field recordings");
		app.failNext("deleteSoundboard", refused);
		click(byText<HTMLButtonElement>("button", "Remove", one(soundboardEditor)));
		await settle();

		expect(isOpen(soundboardEditor)).toBe(true);
		saveFailed();
		expect((await window.actions.getSoundboards()).map(sb => sb.name)).toContain("Field recordings");
		await readMessage();
		await settle();

		click(byText<HTMLButtonElement>("button", "Remove", one(soundboardEditor)));
		expect(await isClosed(soundboardEditor)).toBe(true);
		expect(app.callsTo("deleteSoundboard")).toHaveLength(2);
		expect((await window.actions.getSoundboards()).map(sb => sb.name)).not.toContain("Field recordings");
	});
});
