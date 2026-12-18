/**
 * How the page is brought up for real (`index.html` → `src/renderer/main.ts`): nothing of the
 * interface is loaded before the transport is bound, because its elements reach for
 * `window.events` the moment they are upgraded.
 *
 * Nothing of the renderer is imported here: it is what the page loads, or nothing.
 */

import { afterEach, expect, test } from "vitest";
import indexHtml from "../index.html?raw";
import { boot } from "../src/renderer/boot";
import { createDefaultTransport, installTransport, type Transport } from "../src/transport";
import { MockTransport } from "../src/transport/mock";

const started: Transport[] = [];

afterEach(async () => {
	for (const transport of started.splice(0)) await transport.stop();
	delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
	window.history.replaceState(null, "", "/");
});

	test("the page is brought up on the transport given, and follows what played before it existed", async () => {
		// Only markup: nothing is upgraded until the interface is loaded. The icon of the
		// application is the page's own; the name and the commands are not built yet.
		document.documentElement.innerHTML = indexHtml;
		expect(document.querySelectorAll("ms-titlebar button")).toHaveLength(1);
		expect(document.getElementById("logo")).not.toBeNull();
		expect(document.querySelector("ms-titlebar span")).toBeNull();

		const transport = new MockTransport();
		started.push(transport);
		// A hotkey started a sound while no window existed.
		transport.actions.play("s-applause");

		await boot(async () => transport);
		await new Promise<void>(resolve => setTimeout(resolve, 0));

		// The elements were defined after the transport was bound, and upgraded the markup.
		expect(window.actions).toBe(transport.actions);
		expect([...document.querySelectorAll("ms-titlebar button")].map(button => button.getAttribute("aria-label")))
			.toEqual(["About SoundHotkeys v0.1.0", "Close", "Minimize"]);
	expect(document.querySelector("ms-soundlist .sounds-section .section-title")?.textContent).toBe("Sounds (4)");
	expect(document.querySelectorAll("ms-soundlist ms-grouprow")).toHaveLength(3);
	expect(document.querySelectorAll("ms-soundboardlist ms-soundboard")).toHaveLength(2);
	expect(document.querySelector("#button-openSettings span")?.textContent).toBe("Settings");
	expect(document.querySelector("#button-quitApp span")?.textContent).toBe("Quit");
	expect(document.documentElement.lang).toBe("en");
	// The copy that was started before the window was is followed from the start.
	expect(document.querySelector("ms-seekbar")?.classList.contains("visible")).toBe(true);
	expect(transport.playingInstanceIds()).toHaveLength(1);
});

test("the theme of the profile is applied when the window is created, and kept on the way back", async () => {
	// A light profile: the window is created in it, as it is after a start and every time it
	// comes back from the tray — the window owns no state of its own.
	document.documentElement.innerHTML = indexHtml;
	const light = new MockTransport({ settings: { theme: "light" } });
	started.push(light);
	await boot(async () => light);
	await new Promise<void>(resolve => setTimeout(resolve, 0));
	expect(document.documentElement.getAttribute("data-theme")).toBe("light");

	// The dark profile is what the page starts with: no attribute at all.
	document.documentElement.innerHTML = indexHtml;
	const dark = new MockTransport({ settings: { theme: "dark" } });
	started.push(dark);
	await boot(async () => dark);
	await new Promise<void>(resolve => setTimeout(resolve, 0));
	expect(document.documentElement.hasAttribute("data-theme")).toBe(false);
});

test("a change of soundboard while the window loads never mixes the items of one with the other", async () => {
	document.documentElement.innerHTML = indexHtml;
	const transport = new MockTransport({
		soundboards: [
			{ name: "First", uuid: "board-first", children: [{ sound: "Alpha", uuid: "s-alpha" }] },
			{ name: "Second", uuid: "board-second", children: [{ sound: "Beta", uuid: "s-beta" }] },
		],
		currentSoundboardUuid: "board-first",
	});
	started.push(transport);

	// The snapshot is taken, then stays in flight while the current soundboard changes.
	let release!: () => void;
	const gate = new Promise<void>(resolve => { release = resolve; });
	let taken!: () => void;
	const snapshotTaken = new Promise<void>(resolve => { taken = resolve; });
	const held = Object.create(transport) as Transport;
	// The events keep coming from the mock itself, not from the wrapper.
	held.start = sink => transport.start(sink);
	held.getInitialContent = async () => {
		const content = await transport.getInitialContent();
		taken();
		await gate;
		return content;
	};

	const broughtUp = boot(async () => held);
	await snapshotTaken;
	expect(document.querySelector("ms-soundboardlist ms-soundboard")).toBeNull();
	transport.actions.setCurrentSoundboard("board-second");
	await new Promise<void>(resolve => setTimeout(resolve, 0));
	release();
	await broughtUp;

	// The second one is the one selected, and what is listed is its own sounds: nothing of
	// the first one, whose items the snapshot carried.
	const selected = [...document.querySelectorAll("ms-soundboardlist ms-soundboard")]
		.filter(item => item.classList.contains("selected"));
	expect(selected).toHaveLength(1);
	expect(transport.callsTo("getContainerItems")).toContainEqual(["board-second"]);
	const list = document.querySelector("ms-soundlist") as unknown as { currentSoundboard?: { uuid: string } };
	expect(list.currentSoundboard?.uuid).toBe("board-second");
	const shown = [...document.querySelectorAll("ms-soundlist")].map(item => item.textContent).join(" ");
	expect(shown).toContain("Beta");
	expect(shown).not.toContain("Alpha");
});

test("the transport of where the page runs: the mock in a browser, the backend in Tauri", async () => {
	// A browser: the whole application in memory, with a clock that runs.
	const inBrowser = await createDefaultTransport();
	started.push(inBrowser);
	expect(inBrowser).toBeInstanceOf(MockTransport);
	expect(inBrowser.isNative).toBe(false);

	// Inside Tauri: the backend, by its commands and its events.
	Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
	const inTauri = await createDefaultTransport();
	started.push(inTauri);
	expect(inTauri.isNative).toBe(true);

	// Forced to the mock there all the same, to look at the interface in the real shell.
	window.history.replaceState(null, "", "/?transport=mock");
	const forced = await createDefaultTransport();
	started.push(forced);
	expect(forced).toBeInstanceOf(MockTransport);
});

test("switching A -> B -> A while boot is in flight keeps A even when B resolves last", async () => {
	const transport = new MockTransport({
		soundboards: [
			{ name: "First", uuid: "board-first", children: [{ sound: "Alpha", uuid: "s-alpha" }] },
			{ name: "Second", uuid: "board-second", children: [{ sound: "Beta", uuid: "s-beta" }] },
		],
		currentSoundboardUuid: "board-first",
	});
	started.push(transport);

	let release!: () => void;
	const gate = new Promise<void>(resolve => { release = resolve; });
	let taken!: () => void;
	const snapshotTaken = new Promise<void>(resolve => { taken = resolve; });
	const held = Object.create(transport) as Transport;
	held.start = sink => transport.start(sink);
	held.getInitialContent = async () => {
		const content = await transport.getInitialContent();
		taken();
		await gate;
		return content;
	};
	await installTransport(held);
	document.documentElement.innerHTML = indexHtml;

	const { start } = await import("../src/renderer/index");
	const broughtUp = start(held);
	await snapshotTaken;
	transport.actions.setCurrentSoundboard("board-second");
	await new Promise<void>(resolve => setTimeout(resolve, 0));

	const getItems = transport.actions.getContainerItems;
	let resume!: () => void;
	let signal!: () => void;
	const delayed = new Promise<void>(r => { resume = r; });
	const waiting = new Promise<void>(r => { signal = r; });
	transport.actions.getContainerItems = async id => {
		const items = await getItems(id);
		if (id === "board-second") {
			signal();
			await delayed;
		}
		return items;
	};

	release();
	await waiting;
	transport.actions.setCurrentSoundboard("board-first");
	await new Promise<void>(resolve => setTimeout(resolve, 0));
	resume();
	await broughtUp;
	await new Promise<void>(resolve => setTimeout(resolve, 0));

	const list = document.querySelector("ms-soundlist") as unknown as { currentSoundboard?: { uuid: string } };
	const selected = [...document.querySelectorAll("ms-soundboardlist ms-soundboard")]
		.filter(item => item.classList.contains("selected"));
	expect((await transport.actions.getCurrentSoundboard())?.uuid).toBe("board-first");
	expect(list.currentSoundboard?.uuid).toBe("board-first");
	expect(selected).toHaveLength(1);
	expect(selected[0]?.textContent).toContain("First");
	const shown = document.querySelector("ms-soundlist")?.textContent ?? "";
	expect(shown).toContain("Alpha");
	expect(shown).not.toContain("Beta");
});

test("reverse-order responses for the same UUID (A -> B -> A) keep the newer response", async () => {
	const transport = new MockTransport({
		soundboards: [
			{ name: "First", uuid: "board-first", children: [{ sound: "AlphaOld", uuid: "s-alpha-1" }] },
			{ name: "Second", uuid: "board-second", children: [{ sound: "Beta", uuid: "s-beta" }] },
		],
		currentSoundboardUuid: "board-second",
	});
	started.push(transport);
	await installTransport(transport);
	document.documentElement.innerHTML = indexHtml;

	const { start } = await import("../src/renderer/index");
	await start(transport);
	await new Promise<void>(resolve => setTimeout(resolve, 0));

	let releaseFirstA!: () => void;
	const firstAGate = new Promise<void>(r => { releaseFirstA = r; });
	let firstACalled!: () => void;
	const waitFirstA = new Promise<void>(r => { firstACalled = r; });

	let aCalls = 0;
	const origGetItems = transport.actions.getContainerItems;
	transport.actions.getContainerItems = async id => {
		if (id === "board-first") {
			aCalls += 1;
			if (aCalls === 1) {
				firstACalled();
				await firstAGate;
				return [{
					data: { uuid: "s-alpha-stale", name: "StaleAlpha", volume: 1, keys: [], path: "a.mp3", isGroup: false },
					isPlaying: false,
					isInLinkedSoundboard: false,
				}];
			}
			return [{
				data: { uuid: "s-alpha-fresh", name: "FreshAlpha", volume: 1, keys: [], path: "a2.mp3", isGroup: false },
				isPlaying: false,
				isInLinkedSoundboard: false,
			}];
		}
		return origGetItems(id);
	};

	transport.actions.setCurrentSoundboard("board-first");
	await waitFirstA;
	transport.actions.setCurrentSoundboard("board-second");
	await new Promise<void>(resolve => setTimeout(resolve, 0));
	transport.actions.setCurrentSoundboard("board-first");
	await new Promise<void>(resolve => setTimeout(resolve, 0));

	releaseFirstA();
	await new Promise<void>(resolve => setTimeout(resolve, 0));

	const shown = document.querySelector("ms-soundlist")?.textContent ?? "";
	expect(shown).toContain("FreshAlpha");
	expect(shown).not.toContain("StaleAlpha");
});

test("deleting a soundboard while its items are loading ignores the late response", async () => {
	const transport = new MockTransport({
		soundboards: [
			{ name: "First", uuid: "board-first", children: [{ sound: "Alpha", uuid: "s-alpha" }] },
			{ name: "Second", uuid: "board-second", children: [{ sound: "Beta", uuid: "s-beta" }] },
		],
		currentSoundboardUuid: "board-first",
	});
	started.push(transport);
	await installTransport(transport);
	document.documentElement.innerHTML = indexHtml;

	const { start } = await import("../src/renderer/index");
	await start(transport);
	await new Promise<void>(resolve => setTimeout(resolve, 0));

	let releaseSecond!: () => void;
	const secondGate = new Promise<void>(r => { releaseSecond = r; });
	let secondCalled!: () => void;
	const waitSecond = new Promise<void>(r => { secondCalled = r; });
	const origGetItems = transport.actions.getContainerItems;
	transport.actions.getContainerItems = async id => {
		const items = await origGetItems(id);
		if (id === "board-second") {
			secondCalled();
			await secondGate;
		}
		return items;
	};

	transport.actions.setCurrentSoundboard("board-second");
	await waitSecond;
	await transport.actions.deleteSoundboard("board-second");
	await new Promise<void>(resolve => setTimeout(resolve, 0));
	releaseSecond();
	await new Promise<void>(resolve => setTimeout(resolve, 0));

	const list = document.querySelector("ms-soundlist") as unknown as { currentSoundboard?: { uuid: string } };
	expect(list.currentSoundboard?.uuid).toBe("board-first");
	expect(document.querySelector("ms-soundlist")?.textContent ?? "").toContain("Alpha");
	expect(document.querySelector("ms-soundlist")?.textContent ?? "").not.toContain("Beta");
});

test("stale getContainerItems rejection does not disturb the active soundboard", async () => {
	const transport = new MockTransport({
		soundboards: [
			{ name: "First", uuid: "board-first", children: [{ sound: "Alpha", uuid: "s-alpha" }] },
			{ name: "Second", uuid: "board-second", children: [{ sound: "Beta", uuid: "s-beta" }] },
		],
		currentSoundboardUuid: "board-first",
	});
	started.push(transport);
	await installTransport(transport);
	document.documentElement.innerHTML = indexHtml;

	const { start } = await import("../src/renderer/index");
	await start(transport);
	await new Promise<void>(resolve => setTimeout(resolve, 0));

	let failSecond!: () => void;
	const secondGate = new Promise<void>((_, rej) => { failSecond = () => rej(new Error("stale failure")); });
	let secondCalled!: () => void;
	const waitSecond = new Promise<void>(r => { secondCalled = r; });
	const origGetItems = transport.actions.getContainerItems;
	transport.actions.getContainerItems = async id => {
		if (id === "board-second") {
			secondCalled();
			await secondGate;
		}
		return origGetItems(id);
	};

	transport.actions.setCurrentSoundboard("board-second");
	await waitSecond;
	transport.actions.setCurrentSoundboard("board-first");
	await new Promise<void>(resolve => setTimeout(resolve, 0));
	failSecond();
	await new Promise<void>(resolve => setTimeout(resolve, 0));

	const list = document.querySelector("ms-soundlist") as unknown as { currentSoundboard?: { uuid: string } };
	expect(list.currentSoundboard?.uuid).toBe("board-first");
	expect(document.querySelector("ms-soundlist")?.textContent ?? "").toContain("Alpha");
});
