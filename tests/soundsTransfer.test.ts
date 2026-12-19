/**
 * The dialog that moves the sounds to another folder, or back to the standard one
 * (`docs/roadmaps/10-folders.md`): it prepares the move, asks for it, says how far the
 * copying is, and blocks its own closing while the sounds are on their way.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import {
	all, byText, click, mountApp, one, raise, settle, textOf, type MockTransport,
} from "./helpers/app";
import type { SoundsTransferProgressDto, SoundsTransferResult } from "../src/shared/models/dataInterfaces";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp({ soundboards: [] });
});

afterAll(async () => {
	await app.stop();
});

beforeEach(() => {
	vi.restoreAllMocks();
	// The window is one for the whole file: the sounds are put back where a new profile
	// keeps them, and what a test before left staged or recorded is forgotten.
	void window.actions.saveSettings({ soundsLocation: "" });
	app.clearHistory();
	app.nextTransferPrepare = null;
	app.transferProgressQueue.length = 0;
});

/** The dialog that opened last: an older one may still be going away. */
const dialog = (): HTMLElement => all<HTMLElement>("ms-soundstransfermodal").at(-1)!;
const footer = (): HTMLButtonElement[] => all<HTMLButtonElement>("button", dialog().querySelector(".modal-footer")!);
const isShown = (selector: string, element: Element): boolean => {
	const target = element.querySelector(selector);
	return target !== null && !target.hasAttribute("hidden");
};
/** The stage, read off what the dialog shows: the footer names it, the bar and the error
 * say what within it. */
const stage = (): string => {
	const labels = footer().map(button => button.textContent);
	if (labels.length === 0) return "transferring";
	if (labels.includes("Transfer")) return "confirm";
	if (labels.includes("Retry")) return "error";
	if (labels.length === 1 && labels[0] === "Close") return "success";
	return "preparing";
};
const summary = (): Array<string | null> => all(".sounds-transfer-line, .sounds-transfer-path, .sounds-transfer-size", dialog())
	.map(line => line.textContent);
const stats = (): string | null => dialog().querySelector(".sounds-transfer-stats")?.textContent ?? null;
/** The Escape of the window: the dialog hears it as the backend's Escape arrives. */
const escape = (): void => { document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true })); };
/** The dialog is gone: it leaves the document only after its closing animation has given up. */
const modalGone = async (): Promise<void> => { await new Promise(resolve => setTimeout(resolve, 350)); };
/** The dialog given up from where it stands, and waited out until it is gone from the
 * document: what a test leaves open must not reach into the next one. */
async function escapeClose(): Promise<void> {
	escape();
	await settle();
	await modalGone();
}
/** Stages what the preparing finds, so the dialog has something to ask about. */
const stagePrepare = (target: string): void => {
	app.nextTransferPrepare = {
		sourcePath: "C:\\SoundHotkeys\\Sounds",
		targetPath: target,
		totalBytes: 1536,
	};
};

/** The dialog of the transfer, opened the way the settings form opens it: made for the
 * folder, or for the reset, and left to prepare the move. */
async function openDialog(target: string | null): Promise<HTMLElement> {
	const SoundsTransferModal = customElements.get("ms-soundstransfermodal") as unknown as
		new (target: string | null) => HTMLElement & { open(): Promise<void> };
	void new SoundsTransferModal(target).open();
	await settle();
	return dialog();
}

describe("the dialog of the transfer of the sounds", () => {
	test("opens on the preparing alone, and asks for the move with what it found", async () => {
		// What the preparing finds is staged, as the backend would have scanned it.
		stagePrepare("D:\\NewSounds");
		// The preparing is what the dialog opens with, before the folders are read: a run
		// without a size to it, and the way out of it.
		const SoundsTransferModal = customElements.get("ms-soundstransfermodal") as unknown as
			new (target: string | null) => HTMLElement & { open(): Promise<void> };
		void new SoundsTransferModal("D:\\NewSounds").open();
		expect(dialog()).toBeDefined();
		expect(stage()).toBe("preparing");
		expect(isShown(".sounds-transfer-progress", dialog())).toBe(true);
		expect(dialog().querySelector(".sounds-transfer-bar")!.classList.contains("indeterminate")).toBe(true);
		expect(isShown(".sounds-transfer-summary", dialog())).toBe(false);
		expect(footer().map(button => button.textContent)).toEqual(["Cancel"]);

		await settle();
		// What would move where, and how much of it: asked about, with the two ways to answer.
		expect(stage()).toBe("confirm");
		expect(isShown(".sounds-transfer-progress", dialog())).toBe(false);
		expect(summary()).toEqual([
			"The sounds will be moved to:", "D:\\NewSounds",
			"They are moved from:", "C:\\SoundHotkeys\\Sounds",
			"Total size: 1.5 KB",
		]);
		expect(footer().map(button => button.textContent)).toEqual(["Cancel", "Transfer"]);
		expect(app.callsTo("transferSounds")).toHaveLength(0);

		await escapeClose();
	});

	test("moves the sounds, says how far it is, and says where they are now", async () => {
		// The move confirmed: the copying is said, and the answer comes once everything is
		// copied, saved, and cleaned out after itself.
		const element = await openDialog("D:\\Archive\\Sounds");
		click(byText("button", "Transfer", element));
		await settle();
		expect(stage()).toBe("success");
		expect(summary()).toEqual(["The sounds were moved to:", "D:\\Archive\\Sounds"]);
		expect(footer().map(button => button.textContent)).toEqual(["Close"]);

		// The progress was said under the id of the attempt, in its three phases, and the
		// backend named the folder for the sounds from now on.
		const events = app.sentEvents("soundsTransferProgress");
		expect(events.map(event => event.phase)).toEqual(["preparing", "copying", "finalizing"]);
		expect(new Set(events.map(event => event.operationId)).size).toBe(1);
		expect(app.savedSettings().soundsLocation).toBe("D:\\Archive\\Sounds");

		// Close says so, and goes away.
		click(footer()[0]!);
		await settle();
		await modalGone();
		expect(app.callsTo("transferSounds")).toEqual([["D:\\Archive\\Sounds", expect.any(String)]]);
	});

	test("is cancelled from the button and from Escape, and blocks both while transferring", async () => {
		// A confirm left, takes nothing with it: nothing was asked of the backend to move.
		let element = await openDialog("D:\\NewSounds");
		click(footer()[0]!);
		await settle();
		expect(app.callsTo("transferSounds")).toHaveLength(0);
		await modalGone();

		// Escape is the same leaving.
		element = await openDialog("D:\\NewSounds");
		escape();
		await settle();
		expect(stage()).toBe("confirm");
		await modalGone();

		// While the copying goes on, the dialog loses its buttons and keeps them lost: the
		// window is not to go away in the middle of the move.
		stagePrepare("D:\\NewSounds");
		const holders: Array<() => void> = [];
		const seen: Array<[string | null, string]> = [];
		vi.spyOn(window.actions, "transferSounds").mockImplementation(
			(path: string | null, operationId: string) => {
				seen.push([path, operationId]);
				return new Promise<SoundsTransferResult>(resolve => {
					holders.push(() => resolve({ path: "D:\\NewSounds", isDefault: false }));
				});
			},
		);
		element = await openDialog("D:\\NewSounds");
		expect(stage()).toBe("confirm");
		click(byText("button", "Transfer", element));
		await settle();
		expect(stage()).toBe("transferring");
		expect(footer()).toHaveLength(0);

		escape();
		await settle();
		expect(stage()).toBe("transferring");
		// The background, too: a click on the dimmer closes nothing while it goes on.
		dialog().querySelector(".modal-dimmer")!.dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await settle();
		expect(stage()).toBe("transferring");

		// What is said of the copying is said for the attempt alone, and the dialog follows
		// it: the phase, the bytes, and the share of it in the bar.
		const [, operationId] = seen[0]!;
		const progress: SoundsTransferProgressDto = {
			operationId, phase: "copying", completedBytes: 768, totalBytes: 1536,
		};
		raise("soundsTransferProgress", progress);
		await settle();
		expect(stats()).toBe("768 B of 1.5 KB50%");
		expect(dialog().querySelector(".sounds-transfer-bar")!.getAttribute("style")).toContain("50%");

		// Of another attempt — none can run, but one said late could still arrive — nothing
		// is heard.
		raise("soundsTransferProgress", { ...progress, operationId: "another-attempt" });
		await settle();
		expect(stats()).toBe("768 B of 1.5 KB50%");

		// The copying over, the dialog says where the sounds are now.
		holders[0]!();
		await settle();
		expect(stage()).toBe("success");
		await escapeClose();
	});

	test("says what went wrong, tries again from the preparing, and leaves everything as it was on a close", async () => {
		// The preparing found a folder that already holds sounds: said, with the ways to try
		// again or to leave it.
		app.failNext("prepareSoundsTransfer", { code: "storage.manualTransferRequired", message: "the target holds sounds", retryable: false });
		await openDialog("D:\\NewSounds");
		await settle();
		expect(stage()).toBe("error");
		expect(textOf(".sounds-transfer-error", dialog()))
			.toBe("The target folder already holds sounds of its own. Empty it first, or pick another folder.");
		expect(footer().map(button => button.textContent)).toEqual(["Retry", "Close"]);

		// The check is made anew: the folders may have changed since the attempt that failed.
		click(byText("button", "Retry", dialog()));
		await settle();
		expect(app.callsTo("prepareSoundsTransfer")).toHaveLength(2);
		expect(stage()).toBe("confirm");

		// The move itself can fail too: nothing was lost, and the dialog says so.
		app.failNext("transferSounds", { code: "storage.transferFailed", message: "the disk is full", retryable: true });
		click(byText("button", "Transfer", dialog()));
		await settle();
		expect(stage()).toBe("error");
		expect(textOf(".sounds-transfer-error", dialog()))
			.toBe("The sounds could not be moved. Nothing was lost: the files are where they were.");

		// A close of the failure leaves everything as it was: the mock moved nothing.
		click(byText("button", "Close", dialog()));
		await settle();
		expect(app.savedSettings().soundsLocation).toBe("");
		await modalGone();
	});
});
