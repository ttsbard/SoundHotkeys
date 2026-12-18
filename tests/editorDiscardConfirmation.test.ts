/**
 * Editor modals (sound, group, soundboard) never close when clicking the backdrop,
 * and ask for confirmation before discarding unsaved changes on Escape or Close.
 */

import { afterAll, beforeAll, describe, expect, test } from "vitest";
import {
	byText, click, mountApp, one, settle, typeInto, type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp();
});

afterAll(async () => {
	await app.stop();
});

const gone = async (selector: string): Promise<void> => {
	await new Promise(resolve => setTimeout(resolve, 350));
	expect(document.querySelector(selector)).toBeNull();
};

const pressEscape = (): void => {
	document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true }));
};

describe("editor modals backdrop and unsaved changes", () => {
	test("sound editor ignores backdrop click, closes on Escape when clean, and confirms when dirty", async () => {
		const card = one("ms-sound");
		click(one("button.card-edit span", card));
		await settle();
		const editor = one("ms-soundmodal");

		// Backdrop click does not close.
		click(one(".modal-dimmer", editor));
		await settle();
		expect(document.querySelector("ms-soundmodal")).not.toBeNull();

		// Clean editor closes on Escape without confirmation.
		pressEscape();
		await settle();
		expect(document.querySelector("ms-confirmmodal")).toBeNull();
		await gone("ms-soundmodal");

		// Dirty editor asks before discarding.
		click(one("button.card-edit span", one("ms-sound")));
		await settle();
		const dirtyEditor = one("ms-soundmodal");
		typeInto(one<HTMLInputElement>("ms-textfield input", dirtyEditor), "Changed");
		await settle();

		pressEscape();
		await settle();
		const confirm = one("ms-confirmmodal");
		expect(confirm.textContent).toContain("Close without saving?");

		// Escape cancels only the confirmation dialog.
		pressEscape();
		await gone("ms-confirmmodal");
		expect(document.querySelector("ms-soundmodal")).not.toBeNull();

		// Confirming Discard closes the editor without saving.
		app.clearHistory();
		click(byText<HTMLButtonElement>("button", "Close", dirtyEditor));
		await settle();
		click(byText<HTMLButtonElement>("button", "Discard", one("ms-confirmmodal .modal-footer")));
		await gone("ms-confirmmodal");
		await gone("ms-soundmodal");
		expect(app.callsTo("editPlayable")).toEqual([]);
	});

	test("group editor ignores backdrop click and confirms when dirty", async () => {
		const row = one("ms-grouprow");
		click(one("button.menu", row));
		await settle();
		click(byText<HTMLSpanElement>("button.group-context-menu-item span", "Edit", one(".group-context-menu")));
		await settle();
		const editor = one("ms-groupmodal");

		click(one(".modal-dimmer", editor));
		await settle();
		expect(document.querySelector("ms-groupmodal")).not.toBeNull();

		typeInto(one<HTMLInputElement>("ms-textfield input", editor), "RenamedGroup");
		await settle();

		click(byText<HTMLButtonElement>("button", "Close", editor));
		await settle();
		expect(one("ms-confirmmodal")).toBeDefined();

		click(byText<HTMLButtonElement>("button", "Discard", one("ms-confirmmodal .modal-footer")));
		await gone("ms-confirmmodal");
		await gone("ms-groupmodal");
	});

	test("soundboard editor ignores backdrop click and confirms when dirty", async () => {
		const board = one("ms-soundboard");
		board.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
		await settle();
		// Open edit via actions or menu if present; fallback to clicking edit on board if available.
		const menu = document.querySelector(".soundboard-context-menu");
		if (menu) {
			click(byText<HTMLSpanElement>("button span", "Edit", menu));
		} else {
			await window.actions.getSoundboard("board-default");
			const { SoundboardModal } = await import("../src/renderer/modals");
			void new SoundboardModal().openForEdit("board-default");
		}
		await settle();
		const editor = one("ms-soundboardmodal");

		click(one(".modal-dimmer", editor));
		await settle();
		expect(document.querySelector("ms-soundboardmodal")).not.toBeNull();

		typeInto(one<HTMLInputElement>("ms-textfield input", editor), "RenamedBoard");
		await settle();

		pressEscape();
		await settle();
		expect(one("ms-confirmmodal")).toBeDefined();

		click(byText<HTMLButtonElement>("button", "Discard", one("ms-confirmmodal .modal-footer")));
		await gone("ms-confirmmodal");
		await gone("ms-soundboardmodal");
	});
});
