/**
 * The two transports and the bridge for the drops of the desktop, against a fake Tauri API:
 * the contract every transport keeps (`src/shared/ipcActions.ts`, `ipcEvents.ts`), and what
 * each one does with it.
 */

import { describe, expect, test, vi } from "vitest";
import { actionsKeys } from "../src/shared/ipcActions";
import { eventsKeys } from "../src/shared/ipcEvents";
import { dropPathsOf } from "../src/shared/drop";
import { missingActions, type TransportEventSink } from "../src/transport";
import { MockTransport } from "../src/transport/mock";
import { backendEvents, commandNames, createCommandActions, type CommandActions } from "../src/transport/commands";
import { NativeDropBridge, toNativeDropEvent } from "../src/transport/nativeDrop";
import { TauriTransport, type DragDropPayload, type TauriApi, type TauriWebviewLike, type TauriWindowLike } from "../src/transport/tauri";

describe("the contract", () => {
	test("is kept whole by the mock: every action is there", () => {
		const mock = new MockTransport();
		expect(mock.isNative).toBe(false);
		expect(missingActions(mock.actions)).toEqual([]);
		for (const name of actionsKeys) expect(typeof mock.actions[name], name).toBe("function");
	});

	test("gives every action but the window's own a command of the backend", () => {
		// The × of the title bar is no window API: what it does is the setting's, and the
		// backend says it.
		const windowActions = ["minimize", "toggleMaximizedState", "startWindowDrag", "zoomIncrement", "zoomSet", "zoomGet", "zoomReset"];
		expect(Object.keys(commandNames).sort()).toEqual(actionsKeys.filter(name => !windowActions.includes(name)).sort());
		// A command is in snake_case, named after its action as a rule: what `#[tauri::command]`s
		// answer to.
		for (const [action, command] of Object.entries(commandNames)) {
			expect(command, action).toMatch(/^[a-z]+(_[a-z]+)*$/);
		}
		expect(commandNames).toMatchObject({
			addSounds: "add_sounds", copyOrMovePlayable: "copy_or_move_playable", resetGroupProgress: "reset_group_progress",
			play: "play", stopAll: "stop_all",
			// The two that say what the backend does rather than what the window asks.
			setDeviceVolumeLive: "update_device_volume", getAudioDevices: "list_output_devices",
		});
	});

	test("has every event coming from the backend, or from the window API", () => {
		const windowEvents = ["windowStateChanged", "windowFocusChanged", "zoomFactorChanged"];
		expect([...backendEvents, ...windowEvents].sort()).toEqual([...eventsKeys].sort());
		// The backend's events are its own, by name: `AppEvent::name()` of `ms-core`.
		expect(backendEvents).toContain("groupProgressChanged");
		expect(backendEvents).toContain("playbackEvent");
	});
});

describe("the mock", () => {
	test("refuses a command the way Tauri does: with a plain envelope, never an Error", async () => {
		vi.spyOn(console, "warn").mockImplementation(() => undefined);
		const mock = new MockTransport();
		const refusal = { code: "library.notFound", message: "Playable x is not found", retryable: false };
		mock.refusing = () => refusal;

		// A command that returns something rejects with it.
		await expect(mock.actions.getSettings()).rejects.toEqual(refusal);
		await expect(mock.actions.getSettings()).rejects.not.toBeInstanceOf(Error);
		// A command that returns nothing is not thrown at the caller: it is written down.
		mock.actions.play("s-applause");
		expect(mock.rejected).toEqual([{ name: "play", error: refusal }]);
		mock.refusing = null;
		expect(mock.rejected).toHaveLength(1);
	});

	test("keeps a library the way the backend does, and tells what happens to it", async () => {
		const mock = new MockTransport({
			soundboards: [{ name: "Board", uuid: "b", children: [
				{ sound: "Applause", uuid: "a", keys: [59] },
				{ group: "Reactions", uuid: "g", mode: "shuffle", played: ["r2"], children: [{ sound: "one", uuid: "r1" }, { sound: "two", uuid: "r2" }] },
			] }],
		});
		const items = await mock.actions.getContainerItems("b");
		expect(items.map(item => item.data.name)).toEqual(["Applause", "Reactions"]);
		// A group arrives with its progress.
		expect(items[1]!.data).toMatchObject({ isGroup: true, progress: { groupUuid: "g", playedCount: 1, totalCount: 2, playedChildUuids: ["r2"] } });
		// The first content of a window, and the devices it can pick from.
		const content = await mock.getInitialContent();
		expect(content.soundboards.map(board => board.name)).toEqual(["Board"]);
		expect(content.initialPlayables).toHaveLength(2);
		expect(content.audioDevices.map(device => device.id)).toEqual(["Speakers", "Headphones", "CABLE Input"]);
		expect(content.playingInstances).toEqual([]);

		// Playing a group tells its progress before the copies of the launch.
		mock.actions.play("g");
		expect(mock.sent.map(event => event.name)).toEqual(["groupProgressChanged", "play", "playing", "playbackEvent", "playbackEvent"]);
		expect(mock.callsTo("play")).toEqual([["g"]]);
		mock.advance(100000);
		// Over and done: the copy is reported ended, then that it stopped.
		expect(mock.sentEvents("stop").length).toBeGreaterThan(0);
		expect(mock.playingInstanceIds()).toEqual([]);
	});

	test("gives the dictionary of the saved language, English filling in what it lacks", async () => {
		const [en, ru] = await Promise.all([
			new MockTransport().getLocalization(),
			new MockTransport({ settings: { locale: "ru" } }).getLocalization(),
		]);
		expect(en.locale).toBe("en");
		expect(ru.locale).toBe("ru");
		expect(ru.languages).toEqual([{ locale: "en", name: "English" }, { locale: "ru", name: "Русский" }]);
		// Every English message, in Russian where there is one, and the forms Russian counts with.
		expect(Object.keys(ru.messages).filter(key => !/\.(one|few|many|other)$/.test(key)).sort())
			.toEqual(Object.keys(en.messages).filter(key => !/\.(one|other)$/.test(key)).sort());
		expect(Object.keys(ru.messages).filter(key => /\.(few|many)$/.test(key)).sort())
			.toEqual(["groups.delete.entries.few", "groups.delete.entries.many", "settings.updates.interval.days.few", "settings.updates.interval.days.many", "sounds.adding.few", "sounds.adding.many"]);
	});

	test("is made with the zoom of the settings, as the window is; nothing sets it for that", async () => {
		expect(await new MockTransport().actions.zoomGet()).toBe(1);
		expect(await new MockTransport({ settings: { zoomFactor: 1.5 } }).actions.zoomGet()).toBe(1.5);
		// Out of the range of the window: at its edge.
		expect(await new MockTransport({ settings: { zoomFactor: 5 } }).actions.zoomGet()).toBe(2);
		expect(new MockTransport({ settings: { zoomFactor: 1.5 } }).callsTo("zoomSet")).toHaveLength(0);
	});
});

describe("the commands of the backend", () => {
	test("are invoked under their name, with the arguments of the action by name", async () => {
		const invoke = vi.fn(async () => undefined);
		const actions: CommandActions = createCommandActions(invoke);

		await actions.addSounds([{ uuid: "a", name: "a", volume: 1, keys: [], path: "C:\\a.mp3", isGroup: false }], "g", false, 2);
		expect(invoke).toHaveBeenLastCalledWith("add_sounds", { playables: [expect.objectContaining({ uuid: "a" })], destinationId: "g", moveFile: false, startIndex: 2 });

		await actions.saveSettings({ minimizeToTaskbar: false });
		expect(invoke).toHaveBeenLastCalledWith("save_settings", { settings: { minimizeToTaskbar: false } });
		await actions.seek("instance", 1500);
		expect(invoke).toHaveBeenLastCalledWith("seek", { instanceId: "instance", positionMs: 1500 });
		await actions.getContainerItems("g");
		expect(invoke).toHaveBeenLastCalledWith("get_container_items", { uuid: "g" });
		await actions.getAudioDevices();
		expect(invoke).toHaveBeenLastCalledWith("list_output_devices", undefined);
	});

	test("that return nothing only warn when they fail", async () => {
		const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
		const invoke = vi.fn(async () => { throw { code: "library.notFound", message: "No such playable", retryable: false }; });
		const actions = createCommandActions(invoke);

		expect(() => actions.setCurrentSoundboard("gone")).not.toThrow();
		// The refusal is on its way to the console before the test looks.
		await Promise.resolve();
		expect(warn).toHaveBeenCalledWith("[library.notFound] No such playable");
		// A command of the library rejects for the caller to handle, silently for the console.
		expect(warn).not.toHaveBeenCalledTimes(2);
		await expect(actions.editPlayable({ uuid: "gone", name: "Gone", volume: 1, keys: [], isGroup: false }))
			.rejects.toEqual({ code: "library.notFound", message: "No such playable", retryable: false });
		// A command that returns something rejects for the caller to handle.
		await expect(actions.getSettings()).rejects.toEqual({ code: "library.notFound", message: "No such playable", retryable: false });
	});
});

describe("the transport inside Tauri", () => {
	function fakeTauri() {
		const listeners = new Map<string, (event: { payload: unknown }) => void>();
		const invoke = vi.fn<(command: string, args?: Record<string, unknown>) => Promise<unknown>>(async () => undefined);
		const api: TauriApi = {
			invoke,
			listen: vi.fn(async (name: string, handler: (event: { payload: unknown }) => void) => {
				listeners.set(name, handler);
				return () => { listeners.delete(name); };
			}),
			getWindow: () => windowApi,
			getWebview: () => webviewApi,
		};
		const emit = (name: string, payload: unknown): void => { listeners.get(name)?.({ payload }); };
		let resized: () => void = () => undefined;
		let focused: (event: { payload: boolean }) => void = () => undefined;
		let dropped: (event: { payload: DragDropPayload }) => void = () => undefined;
		const windowApi: TauriWindowLike = {
			minimize: vi.fn(async () => undefined),
			toggleMaximize: vi.fn(async () => undefined),
			startDragging: vi.fn(async () => undefined),
			isMaximized: vi.fn(async () => false),
			onResized: vi.fn(async (handler: () => void) => { resized = handler; return () => undefined; }),
			onFocusChanged: vi.fn(async (handler: (event: { payload: boolean }) => void) => { focused = handler; return () => undefined; }),
		};
		const webviewApi: TauriWebviewLike = {
			setZoom: vi.fn(async () => undefined),
			onDragDropEvent: vi.fn(async (handler: (event: { payload: DragDropPayload }) => void) => { dropped = handler; return () => undefined; }),
		};
		return { api, invoke, emit, listeners, windowApi, webviewApi, resize: () => resized(), blur: () => focused({ payload: false }), drop: (payload: DragDropPayload) => dropped({ payload }) };
	}

	test("binds every action, and the window's own to the window API", async () => {
		const tauri = fakeTauri();
		const transport = new TauriTransport(tauri.api);
		expect(transport.isNative).toBe(true);
		expect(missingActions(transport.actions)).toEqual([]);

		transport.actions.minimize();
		transport.actions.toggleMaximizedState();
		transport.actions.startWindowDrag();
		await Promise.resolve();
		expect(tauri.windowApi.minimize).toHaveBeenCalledTimes(1);
		expect(tauri.windowApi.toggleMaximize).toHaveBeenCalledTimes(1);
		expect(tauri.windowApi.startDragging).toHaveBeenCalledTimes(1);

		// The × of the title bar is no window API any more: what it does is the setting's,
		// and the backend says it.
		transport.actions.close();
		await Promise.resolve();
		expect(tauri.invoke).toHaveBeenCalledWith("close_main_window", undefined);
	});

	test("routes what the backend emits to the sink, under the name of the event", async () => {
		const tauri = fakeTauri();
		const transport = new TauriTransport(tauri.api);
		const sink = vi.fn<TransportEventSink>();
		await transport.start(sink);

		// The window told how it is right away, for a titlebar that starts maximized.
		expect(sink.mock.calls).toEqual([["windowStateChanged", "restored"]]);
		sink.mock.calls.length = 0;
		// One listener per event of the backend, and three of the window API.
		expect([...tauri.listeners.keys()].sort()).toEqual([...backendEvents].sort());
		expect(tauri.webviewApi.onDragDropEvent).toHaveBeenCalledTimes(1);

		tauri.emit("groupProgressChanged", { groupUuid: "g", playedCount: 1, totalCount: 2, playedChildUuids: ["a"] });
		tauri.emit("settingsChanged", { locale: "ru" });
		expect(sink.mock.calls).toEqual([
			["groupProgressChanged", { groupUuid: "g", playedCount: 1, totalCount: 2, playedChildUuids: ["a"] }],
			["settingsChanged", { locale: "ru" }],
		]);
		// The window API says what it is asked, in the events of the contract.
		sink.mock.calls.length = 0;
		tauri.blur();
		expect(sink.mock.calls).toEqual([["windowFocusChanged", false]]);
		sink.mock.calls.length = 0;
		tauri.windowApi.isMaximized = vi.fn(async () => true);
		tauri.resize();
		await Promise.resolve();
		await Promise.resolve();
		expect(sink.mock.calls).toEqual([["windowStateChanged", "maximized"]]);

		// Stopped, nothing is listened to anymore.
		await transport.stop();
		expect(tauri.listeners.size).toBe(0);
	});

	test("keeps the zoom factor itself: the webview cannot be asked for it", async () => {
		const tauri = fakeTauri();
		const transport = new TauriTransport(tauri.api);
		const sink = vi.fn<TransportEventSink>();
		await transport.start(sink);
		sink.mock.calls.length = 0;

		// A webview starts at 100%.
		expect(await transport.actions.zoomGet()).toBe(1);
		void transport.actions.zoomSet(1.5);
		await Promise.resolve();
		expect(tauri.webviewApi.setZoom).toHaveBeenLastCalledWith(1.5);
		expect(sink.mock.calls).toEqual([["zoomFactorChanged", 1.5]]);
		expect(await transport.actions.zoomGet()).toBe(1.5);
		// The shortcuts go by steps, and never out of bounds.
		void transport.actions.zoomIncrement(0.1);
		await Promise.resolve();
		expect(await transport.actions.zoomGet()).toBeCloseTo(1.6);
		void transport.actions.zoomSet(5);
		await Promise.resolve();
		expect(await transport.actions.zoomGet()).toBe(2);
		void transport.actions.zoomSet(0.01);
		await Promise.resolve();
		expect(await transport.actions.zoomGet()).toBe(0.2);
		void transport.actions.zoomReset();
		await Promise.resolve();
		expect(await transport.actions.zoomGet()).toBe(1);
	});

	test("starts from the zoom the window was made with, which the first content tells", async () => {
		const tauri = fakeTauri();
		const content = {
			settings: { locale: "en", zoomFactor: 1.5 }, soundboards: [], initialPlayables: [],
			shouldShowChangelog: false, audioDevices: [], playingInstances: [],
		};
		tauri.invoke.mockResolvedValue(content);
		const transport = new TauriTransport(tauri.api);
		await transport.getInitialContent();

		// The shell set the webview's scale when it made the window: the page is not asked to.
		expect(await transport.actions.zoomGet()).toBe(1.5);
		expect(tauri.webviewApi.setZoom).not.toHaveBeenCalled();
		// The shortcuts step on from it.
		void transport.actions.zoomIncrement(0.1);
		await Promise.resolve();
		expect(await transport.actions.zoomGet()).toBeCloseTo(1.6);
		expect(tauri.webviewApi.setZoom).toHaveBeenLastCalledWith(expect.closeTo(1.6, 10));

		// A profile that has no zoom: at 100%, as a webview starts.
		const plain = { ...content, settings: { locale: "en" } };
		tauri.invoke.mockResolvedValue(plain);
		const fresh = new TauriTransport(tauri.api);
		await fresh.getInitialContent();
		expect(await fresh.actions.zoomGet()).toBe(1);
	});

	test("asks again for the first content while the backend is still setting up", async () => {
		const tauri = fakeTauri();
		const content = { settings: { locale: "en" }, soundboards: [], initialPlayables: [], shouldShowChangelog: false, audioDevices: [], playingInstances: [] };
		tauri.invoke.mockRejectedValueOnce(new Error("state not managed")).mockRejectedValueOnce(new Error("state not managed")).mockResolvedValue(content);
		const transport = new TauriTransport(tauri.api);

		expect(await transport.getInitialContent()).toEqual(content);
		expect(tauri.invoke.mock.calls.map(call => call[0])).toEqual(["get_initial_content", "get_initial_content", "get_initial_content"]);

		// Nonsense is not taken for content.
		tauri.invoke.mockResolvedValue({ hello: "world" });
		await expect(transport.getInitialContent()).rejects.toThrow("invalid initial content");
	});

	test("asks the dictionary with the command of the bootstrap", async () => {
		const tauri = fakeTauri();
		const snapshot = { requestedLocale: "ru", locale: "ru", languages: [], messages: {}, diagnostics: [] };
		tauri.invoke.mockResolvedValue(snapshot);
		expect(await new TauriTransport(tauri.api).getLocalization()).toEqual(snapshot);
		expect(tauri.invoke.mock.calls.at(-1)?.[0]).toBe("get_localization");
	});
});

describe("the drops of the desktop", () => {
	test("come in CSS pixels", () => {
		// Tauri reports physical pixels: at 200% they are worth half.
		expect(toNativeDropEvent({ type: "enter", paths: ["C:\\a.mp3"], position: { x: 200, y: 300 } }, 2))
			.toEqual({ type: "enter", paths: ["C:\\a.mp3"], position: { x: 100, y: 150 } });
		expect(toNativeDropEvent({ type: "over", position: { x: 10, y: 20 } }))
			.toEqual({ type: "over", position: { x: 10, y: 20 } });
		// Without a position, the corner of the window; without a ratio, as reported.
		expect(toNativeDropEvent({ type: "drop", paths: ["C:\\b.mp3"] }, 0))
			.toEqual({ type: "drop", paths: ["C:\\b.mp3"], position: { x: 0, y: 0 } });
		expect(toNativeDropEvent({ type: "leave" })).toEqual({ type: "leave" });
	});

	test("are replayed on the element under the pointer as the drag events the page knows", () => {
		const first = document.createElement("div");
		const second = document.createElement("div");
		// jsdom has no layout: the element under the pointer is the one the test says it is.
		const under = vi.fn<(x: number, y: number) => Element | null>(() => first);
		Object.defineProperty(document, "elementFromPoint", { configurable: true, value: under });
		const seen: string[] = [];
		first.addEventListener("dragenter", () => { seen.push("first: enter"); });
		first.addEventListener("dragleave", () => { seen.push("first: leave"); });
		first.addEventListener("drop", (event: Event) => { seen.push(`first: drop ${dropPathsOf(event)?.join(",")}`); });
		second.addEventListener("dragenter", () => { seen.push("second: enter"); });
		second.addEventListener("drop", (event: Event) => { seen.push(`second: drop ${dropPathsOf(event)?.join(",") ?? "nothing"}`); });
		const bridge = new NativeDropBridge(document);

		bridge.handle({ type: "enter", paths: ["C:\\a.mp3"], position: { x: 10, y: 10 } });
		bridge.handle({ type: "over", position: { x: 10, y: 10 } });
		under.mockReturnValue(second);
		bridge.handle({ type: "over", position: { x: 50, y: 50 } });
		bridge.handle({ type: "drop", paths: ["C:\\a.mp3", "C:\\b.mp3"], position: { x: 50, y: 50 } });
		// The drop ends the drag: a report after it finds no target.
		bridge.handle({ type: "leave" });

		// Like a browser, the element entered is told before the one left, and the paths are
		// there as the drop arrives.
		expect(seen).toEqual(["first: enter", "second: enter", "first: leave", "second: drop C:\\a.mp3,C:\\b.mp3"]);
		// A drop that carries no file attaches nothing, as any drop without them.
		under.mockReturnValue(first);
		bridge.handle({ type: "enter", paths: [], position: { x: 10, y: 10 } });
		bridge.handle({ type: "drop", paths: [], position: { x: 10, y: 10 } });
		expect(seen.slice(4)).toEqual(["first: enter", "first: drop "]);
		// A report after the drop finds nothing to tell: the drag is over.
		bridge.handle({ type: "leave" });
		expect(seen).toHaveLength(6);
	});
});
