import { afterEach, expect, test } from "vitest";
import indexHtml from "../index.html?raw";
import { MockTransport, installTransport } from "../src/transport";

const started: MockTransport[] = [];

afterEach(async () => {
	while (started.length) await started.pop()!.stop();
	document.documentElement.innerHTML = "";
});

test("unfinished imports at startup prompt the user and resume or cancel with the original operationId", async () => {
	const transport = new MockTransport({
		soundboards: [{ name: "First", uuid: "board-first", children: [] }],
		currentSoundboardUuid: "board-first",
	});
	started.push(transport);
	const origInitial = transport.getInitialContent.bind(transport);
	transport.getInitialContent = async () => ({
		...(await origInitial()),
		unfinishedImports: [
			{
				operationId: "op-resume-1",
				playables: [{ uuid: "s-resume", name: "ResumeClip", volume: 1, keys: [], path: "C:\\tmp\\resume.mp3", isGroup: false }],
				destinationId: "board-first",
				moveFile: true,
				startIndex: null,
				staged: true,
			},
			{
				operationId: "op-cancel-2",
				playables: [{ uuid: "s-cancel", name: "CancelClip", volume: 1, keys: [], path: "C:\\tmp\\cancel.mp3", isGroup: false }],
				destinationId: "board-first",
				moveFile: false,
				startIndex: null,
				staged: false,
			},
		],
	});
	const addCalls: unknown[][] = [];
	const cancelCalls: string[] = [];
	transport.actions.addSounds = async (...args) => {
		addCalls.push(args);
		return { status: "saved", containerUuid: "board-first" };
	};
	transport.actions.cancelUnfinishedImport = async id => {
		cancelCalls.push(id);
	};

	await installTransport(transport);
	document.documentElement.innerHTML = indexHtml;

	const { start } = await import("../src/renderer/index");
	await start(transport);
	await new Promise<void>(resolve => setTimeout(resolve, 20));

	// First prompt: resume op-resume-1
	const firstConfirm = document.querySelector("ms-confirmmodal");
	expect(firstConfirm).not.toBeNull();
	expect(firstConfirm?.textContent ?? "").toContain("op-resume-1");
	const addBtn = Array.from(firstConfirm!.querySelectorAll("button")).find(b => b.textContent?.trim() === "Add");
	expect(addBtn).toBeDefined();
	addBtn!.click();
	await new Promise<void>(resolve => setTimeout(resolve, 350));

	// Second prompt: cancel op-cancel-2
	const secondConfirm = document.querySelector("ms-confirmmodal");
	expect(secondConfirm).not.toBeNull();
	expect(secondConfirm?.textContent ?? "").toContain("op-cancel-2");
	const cancelBtn = Array.from(secondConfirm!.querySelectorAll("button")).find(b => b.textContent?.trim() === "Cancel");
	expect(cancelBtn).toBeDefined();
	cancelBtn!.click();
	await new Promise<void>(resolve => setTimeout(resolve, 50));

	expect(addCalls).toHaveLength(1);
	expect(addCalls[0]?.[4]).toBe("op-resume-1");
	expect(addCalls[0]?.[2]).toBe(true);
	expect(cancelCalls).toEqual(["op-cancel-2"]);
});
