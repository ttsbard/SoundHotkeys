/**
 * The queue the settings are saved through (`src/renderer/util/settingsQueue.ts`), on its own
 * (`docs/roadmaps/06-settings-gemini.md`, task 1): one write at a time; what changes meanwhile
 * waits by field, and goes as one patch with the last value of each; a refused write saves
 * nothing of its patch, and is told; nothing but a change is written.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi, type Mock } from "vitest";
import { installTransport, MockTransport } from "../src/transport";
import type { ISettingsData, OptionalSettings } from "../src/shared/models/dataInterfaces";
import { SettingsQueue, type SettingsRefusal } from "../src/renderer/util/settingsQueue";

/** One write the queue asked the backend with, not answered until the test says so. */
interface Write {
	patch: OptionalSettings;
	resolve(): void;
	reject(error: unknown): void;
}

let backend: MockTransport;
let settings!: ISettingsData;
let asked: Write[];
let queue: SettingsQueue;
let refused: Mock<(refusal: SettingsRefusal) => void>;

beforeAll(async () => {
	backend = new MockTransport();
	await installTransport(backend);
});

/** Lets what the queue started run to the end: the answers come in microtasks. */
async function settle(): Promise<void> {
	for (let turn = 0; turn < 10; turn++) await Promise.resolve();
}

beforeEach(() => {
	vi.restoreAllMocks();
	settings = backend.savedSettings();
	asked = [];
	vi.spyOn(window.actions, "saveSettings").mockImplementation(patch => new Promise<void>((resolve, reject) => {
		asked.push({ patch, resolve: () => resolve(), reject: error => reject(error) });
	}));
	queue = new SettingsQueue();
	refused = vi.fn();
	queue.onRefused.addHandler(refused);
});

afterAll(async () => {
	await backend.stop();
});

const refusal = { code: "settings.saveFailed", message: "Settings.json is locked by another process", retryable: true };
const patches = (): OptionalSettings[] => asked.map(write => write.patch);

/** Whether the promise is still waiting. */
const pending = async (promise: Promise<unknown>): Promise<boolean> => {
	const state = await Promise.race([promise.then(() => "settled", () => "settled"), Promise.resolve("pending")]);
	return state === "pending";
};

describe("the queue of the settings", () => {
	test("writes one at a time, and what changes meanwhile as one patch, with the last value of each field", async () => {
		queue.confirm(settings);
		const first = queue.push({ locale: "ru" });
		const second = queue.push({ theme: "light", mainDeviceVolume: 0.5 });
		const third = queue.push({ locale: "en" });
		await settle();
		expect(patches()).toEqual([{ locale: "ru" }]);
		expect(await pending(first)).toBe(true);

		// The first write answered: the rest goes out as one patch. Of the language, changed
		// twice, the last value is the one that goes.
		asked[0]!.resolve();
		await settle();
		await expect(first).resolves.toBeUndefined();
		expect(asked[1]!.patch).toEqual({ theme: "light", mainDeviceVolume: 0.5, locale: "en" });
		expect(await pending(second)).toBe(true);

		asked[1]!.resolve();
		await settle();
		await expect(Promise.all([second, third])).resolves.toEqual([undefined, undefined]);
		expect(asked).toHaveLength(2);
		expect(queue.isIdle).toBe(true);
	});

	test("writes nothing for a field set to what it is saved as already", async () => {
		queue.confirm(settings);
		await expect(queue.push({ locale: "en", pttKeys: [], quickActionKeys: { stopSounds: [] } })).resolves.toBeUndefined();
		expect(asked).toHaveLength(0);

		// Set to the value a change not saved yet is to save as: done when that change is, and
		// written once.
		const first = queue.push({ locale: "ru" });
		const same = queue.push({ locale: "ru" });
		await settle();
		expect(asked).toHaveLength(1);
		asked[0]!.resolve();
		await settle();
		await expect(Promise.all([first, same])).resolves.toEqual([undefined, undefined]);
		expect(asked).toHaveLength(1);

		// While a change is on its way, the value saved now is a change still: that change is
		// about to replace it.
		const onItsWay = queue.push({ theme: "light" });
		const back = queue.push({ theme: settings.theme });
		await settle();
		asked[1]!.resolve();
		await settle();
		expect(asked[2]!.patch).toEqual({ theme: "dark" });
		asked[2]!.resolve();
		await settle();
		await expect(Promise.all([onItsWay, back])).resolves.toEqual([undefined, undefined]);
		expect(queue.confirmed?.theme).toBe("dark");
	});

	test("takes the fields as saved once their write went through: the next patch starts from them", async () => {
		queue.confirm(settings);
		void queue.push({ locale: "ru" });
		await settle();
		// The backend tells the same before it answers; the queue does not wait for the telling.
		asked[0]!.resolve();
		await settle();
		expect(queue.confirmed?.locale).toBe("ru");

		// Nothing more is written for what a write carried.
		await expect(queue.push({ locale: "ru" })).resolves.toBeUndefined();
		expect(asked).toHaveLength(1);
	});

	test("carries the quick actions as the whole map, the actions that did not change as they are saved", async () => {
		queue.confirm({ ...settings, quickActionKeys: { stopSounds: [59], playRandomSound: [60] } });
		void queue.push({ quickActionKeys: { toggleKeybinds: [61] } });
		await settle();
		expect(patches()).toEqual([
			{ quickActionKeys: { stopSounds: [59], playRandomSound: [60], toggleKeybinds: [61] } },
		]);
		asked[0]!.resolve();
		await settle();

		// One unbound is left out of the map, as an action without a hotkey has no entry.
		void queue.push({ quickActionKeys: { stopSounds: [] } });
		await settle();
		expect(asked[1]!.patch).toEqual({ quickActionKeys: { playRandomSound: [60], toggleKeybinds: [61] } });
		expect(queue.quickActionKeys()).toEqual({ playRandomSound: [60], toggleKeybinds: [61] });

		// Two actions changed while a write is on its way: both in the next map, the others kept.
		asked[1]!.resolve();
		await settle();
		void queue.push({ theme: "light" });
		void queue.push({ quickActionKeys: { playRandomSound: [62], toggleSoundLooping: [63] } });
		await settle();
		asked[2]!.resolve();
		await settle();
		expect(asked[3]!.patch).toEqual({
			quickActionKeys: { playRandomSound: [62], toggleKeybinds: [61], toggleSoundLooping: [63] },
		});
		asked[3]!.resolve();
		await settle();
		expect(queue.quickActionKeys()).toEqual({ playRandomSound: [62], toggleKeybinds: [61], toggleSoundLooping: [63] });
	});

	test("a refused write refuses its changes, is told with its patch, and leaves nothing in the patch after it", async () => {
		queue.confirm(settings);
		const written = queue.push({ theme: "light", quickActionKeys: { stopSounds: [59] } });
		await settle();
		asked[0]!.reject(refusal);
		await settle();
		await expect(written).rejects.toEqual(refusal);
		expect(refused).toHaveBeenCalledTimes(1);
		expect(refused).toHaveBeenCalledWith({
			patch: { theme: "light", quickActionKeys: { stopSounds: [59] } },
			error: refusal,
		});
		// What is saved is as it was.
		expect(queue.confirmed?.theme).toBe("dark");
		expect(queue.quickActionKeys()).toEqual({});
		expect(queue.isPending("theme")).toBe(false);

		// The next patch does not carry what was refused.
		void queue.push({ quickActionKeys: { playRandomSound: [60] } });
		await settle();
		expect(asked[1]!.patch).toEqual({ quickActionKeys: { playRandomSound: [60] } });
		asked[1]!.resolve();
		await settle();
		expect(refused).toHaveBeenCalledTimes(1);
		expect(queue.quickActionKeys()).toEqual({ playRandomSound: [60] });
	});

	test("a refusal does not undo a newer change of the same field, which goes out after it", async () => {
		queue.confirm(settings);
		const first = queue.push({ mainDeviceVolume: 0.25 });
		const last = queue.push({ mainDeviceVolume: 0.5 });
		await settle();
		// The field is not the refusal's to put back: a change of it is waiting.
		expect(queue.isPending("mainDeviceVolume")).toBe(true);
		expect(queue.pendingValue("mainDeviceVolume")).toBe(0.5);
		asked[0]!.reject(refusal);
		await settle();
		await expect(first).rejects.toEqual(refusal);
		expect(asked[1]!.patch).toEqual({ mainDeviceVolume: 0.5 });
		asked[1]!.resolve();
		await settle();
		await expect(last).resolves.toBeUndefined();
		expect(queue.isPending("mainDeviceVolume")).toBe(false);
		expect(queue.confirmed?.mainDeviceVolume).toBe(0.5);
	});

	test("a value replaced before it was written is settled by the write that carried what took its place", async () => {
		queue.confirm(settings);
		const onItsWay = queue.push({ theme: "light" });
		const replaced = queue.push({ locale: "ru" });
		const last = queue.push({ locale: "en" });
		await settle();
		// The first write does not settle it: its field was not in it.
		asked[0]!.resolve();
		await settle();
		await expect(onItsWay).resolves.toBeUndefined();
		expect(await pending(replaced)).toBe(true);
		expect(asked[1]!.patch).toEqual({ locale: "en" });
		asked[1]!.resolve();
		await settle();
		await expect(Promise.all([replaced, last])).resolves.toEqual([undefined, undefined]);
		expect(queue.confirmed?.locale).toBe("en");

		// And refused with that write: the first value of the field waits behind a write, a
		// second takes its place, and the one carrying the second is refused.
		void queue.push({ theme: "dark" });
		const superseded = queue.push({ mainDeviceVolume: 0.3 });
		void queue.push({ mainDeviceVolume: 0.7 });
		await settle();
		expect(await pending(superseded)).toBe(true);
		asked[2]!.resolve();
		await settle();
		expect(asked[3]!.patch).toEqual({ mainDeviceVolume: 0.7 });
		asked[3]!.reject(refusal);
		await settle();
		await expect(superseded).rejects.toEqual(refusal);
		expect(queue.confirmed?.mainDeviceVolume).toBe(settings.mainDeviceVolume);
	});

	test("flushes: everything waiting is written before it resolves", async () => {
		queue.confirm(settings);
		void queue.push({ locale: "ru" });
		void queue.push({ theme: "light" });
		const flushed = vi.fn();
		void queue.flush().then(flushed);
		await settle();
		expect(flushed).not.toHaveBeenCalled();
		asked[0]!.resolve();
		await settle();
		expect(flushed).not.toHaveBeenCalled();
		asked[1]!.resolve();
		await settle();
		expect(flushed).toHaveBeenCalledTimes(1);
		// Nothing to write: at once.
		await expect(queue.flush()).resolves.toBeUndefined();
		// A refusal on the way is told, and ends the flush all the same.
		void queue.push({ closeAction: "exit" });
		const flushing = queue.flush();
		asked[2]!.reject(refusal);
		await flushing;
		expect(refused).toHaveBeenCalledTimes(1);
	});

	test("knows nothing of what is saved until told, and writes every change until then", async () => {
		const written = queue.push({ locale: "en" });
		await settle();
		// Saved as that already, as far as the backend knows — which the window was not told of.
		expect(patches()).toEqual([{ locale: "en" }]);
		expect(queue.confirmed).toBeNull();
		queue.confirm(settings);
		expect(queue.pendingValue("locale")).toBe("en");
		expect(queue.isPending("locale")).toBe(true);
		asked[0]!.resolve();
		await settle();
		await expect(written).resolves.toBeUndefined();
		expect(queue.confirmed?.locale).toBe("en");
	});
});
