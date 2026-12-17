/**
 * An import that was saved, but whose original files had to be kept: the editor closes all the
 * same (the sounds are in the library), and the window says which files stayed and why.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import { MultiSoundModal, SoundModal } from "../src/renderer/modals";
import { IImportCleanupFailure } from "../src/shared/models/dataInterfaces";
import { byText, click, mountApp, one, settle, textOf, type MockTransport } from "./helpers/app";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp();
});

afterAll(async () => {
	await app.stop();
});

const editor = "ms-soundmodal";
const multiEditor = "ms-multisoundmodal";
const message = "ms-messagemodal";
const kept: IImportCleanupFailure = {
	soundUuid: "s-held",
	sourcePath: "C:\\Downloads\\held.mp3",
	destinationPath: "C:\\Sounds\\held.mp3",
	reason: "source file changed after import",
};
const isOpen = (selector: string): boolean => document.querySelector(selector) !== null;
/** The modal is removed once its closing animation is over, 300 ms at most. */
const isClosed = async (selector: string): Promise<boolean> => {
	await new Promise(resolve => setTimeout(resolve, 350));
	return !isOpen(selector);
};
/** The next answer of `addSounds`: saved, with these files kept (`undefined` for none). */
const answer = (cleanupFailures?: IImportCleanupFailure[]): void => {
	vi.spyOn(window.actions, "addSounds").mockResolvedValue({
		status: "saved",
		containerUuid: "board-default",
		...(cleanupFailures ? { cleanupFailures } : {}),
	});
};
/** Leaves the message, which takes the answer of its only button, and waits until it is gone. */
const readMessage = async (): Promise<void> => {
	click(one(`${message} button`));
	expect(await isClosed(message)).toBe(true);
};

beforeEach(() => {
	vi.restoreAllMocks();
});

describe("an import that was saved with its original files kept", () => {
	test("the editor of a sound closes, and the kept file is listed with its reason", async () => {
		const modal = new SoundModal();
		void modal.openForAdd("C:\\Downloads\\held.mp3", "board-default");
		await settle();
		expect(isOpen(editor)).toBe(true);
		answer([kept]);

		click(byText<HTMLButtonElement>("button", "Add", one(editor)));
		expect(await isClosed(editor)).toBe(true);
		await settle();

		// A warning, not an error: the sound is in the library.
		expect(textOf("h1", one(message))).toBe("Some original files were kept");
		const list = one(`${message} ul`);
		expect([...list.children].map(item => item.textContent?.trim())).toEqual([
			"C:\\Downloads\\held.mp3 — source file changed after import",
		]);
		await readMessage();
	});

	test("nothing is said when every original file was removed", async () => {
		const modal = new SoundModal();
		void modal.openForAdd("C:\\Downloads\\moved.mp3", "board-default");
		await settle();
		answer();

		click(byText<HTMLButtonElement>("button", "Add", one(editor)));
		expect(await isClosed(editor)).toBe(true);
		await settle();

		expect(isOpen(message)).toBe(false);
	});

	test("the editor of several sounds says the same", async () => {
		const modal = new MultiSoundModal();
		void modal.openForAdd(["C:\\Downloads\\held.mp3", "C:\\Downloads\\held-too.mp3"], null);
		await settle();
		expect(isOpen(multiEditor)).toBe(true);
		answer([kept, { ...kept, soundUuid: "s-held-too", sourcePath: "C:\\Downloads\\held-too.mp3", reason: "The file is used by another process." }]);

		click(byText<HTMLButtonElement>("button", "Add", one(multiEditor)));
		expect(await isClosed(multiEditor)).toBe(true);
		await settle();

		expect(textOf("h1", one(message))).toBe("Some original files were kept");
		expect(one(`${message} ul`).children).toHaveLength(2);
		expect(textOf("ul li:last-child", one(message))).toBe(
			"C:\\Downloads\\held-too.mp3 — The file is used by another process.");
		await readMessage();
	});
});
