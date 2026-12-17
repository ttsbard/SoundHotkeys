/**
 * The operation id of an import: a request that is sent again for the same import carries the id of the attempt, so that nothing is imported twice; an import that changed is another attempt.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import { MultiSoundModal, SoundModal } from "../src/renderer/modals";
import ImportAttempt from "../src/renderer/util/importAttempt";
import { byText, click, mountApp, one, settle, type MockTransport } from "./helpers/app";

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
const isOpen = (selector: string): boolean => document.querySelector(selector) !== null;
const saved = { status: "saved", containerUuid: "board-default" } as const;
/** The operation ids `addSounds` was asked with. */
const operationIds = (spy: ReturnType<typeof vi.spyOn>): (string | undefined)[] =>
	spy.mock.calls.map((call: unknown[]) => call[4] as string | undefined);

beforeEach(() => {
	vi.restoreAllMocks();
});

describe("an import attempt", () => {
	const attempt = new ImportAttempt();

	test("the same import has the same id, whatever is asked in between", () => {
		const id = attempt.for(["a.mp3", null, false, undefined]);
		expect(id).toMatch(/^[0-9a-f-]{36}$/);
		expect(attempt.for(["a.mp3", null, false, undefined])).toBe(id);
	});

	test("an import that changed is another attempt", () => {
		const id = attempt.for(["a.mp3", null, false, undefined]);
		expect(attempt.for(["b.mp3", null, false, undefined])).not.toBe(id);
		expect(attempt.for(["a.mp3", "group", false, undefined])).not.toBe(id);
		expect(attempt.for(["a.mp3", null, true, undefined])).not.toBe(id);
		expect(attempt.for(["a.mp3", null, false, 2])).not.toBe(id);
	});
});

describe("a retried import", () => {
	test("the editor of a sound sends the operation id of the attempt again", async () => {
		const spy = vi.spyOn(window.actions, "addSounds")
			.mockRejectedValueOnce(new Error("the answer was lost"))
			.mockResolvedValueOnce(saved);
		const modal = new SoundModal();
		void modal.openForAdd("C:\\Downloads\\retry.mp3", "board-default");
		await settle();
		expect(isOpen(editor)).toBe(true);

		click(byText<HTMLButtonElement>("button", "Add", one(editor)));
		await settle();
		// The import failed: the editor stays for another try.
		expect(isOpen(editor)).toBe(true);
		click(one(`${message} button`));
		await settle();

		click(byText<HTMLButtonElement>("button", "Add", one(editor)));
		// The modal is removed once its closing animation is over, 300 ms at most.
		await new Promise(resolve => setTimeout(resolve, 350));
		expect(isOpen(editor)).toBe(false);

		const ids = operationIds(spy);
		expect(ids).toHaveLength(2);
		expect(ids[0]).toMatch(/^[0-9a-f-]{36}$/);
		expect(ids[1]).toBe(ids[0]);
	});

	test("the editor of several sounds sends it too", async () => {
		const spy = vi.spyOn(window.actions, "addSounds").mockResolvedValue(saved);
		const modal = new MultiSoundModal();
		void modal.openForAdd(["C:\\Downloads\\one.mp3", "C:\\Downloads\\two.mp3"], "board-default");
		await settle();
		expect(isOpen(multiEditor)).toBe(true);

		click(byText<HTMLButtonElement>("button", "Add", one(multiEditor)));
		await settle();

		const ids = operationIds(spy);
		expect(ids).toHaveLength(1);
		expect(ids[0]).toMatch(/^[0-9a-f-]{36}$/);
	});
});
