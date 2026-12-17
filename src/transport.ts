/**
 * The link between the interface and the application.
 *
 * The elements only know `window.actions` and `window.events`, the contracts of the fork
 * (`src/shared/ipcActions.ts`, `ipcEvents.ts`). What stands behind them is a `Transport`:
 *
 * - `TauriTransport`: the commands of the backend through `invoke`, its events through
 *   `listen` (`transport/tauri.ts`, `transport/commands.ts`);
 * - `MockTransport`: the whole application in memory, for a browser and for the tests
 *   (`transport/mock.ts`).
 *
 * A window is created anew every time it leaves the tray, so it owns no state: at start it
 * hydrates everything from `getInitialContent()` and from the dictionary of
 * `getLocalization()`.
 */

import { Event, type ExposedEvent } from "./shared/events";
import { actionsKeys, type Actions } from "./shared/ipcActions";
import { eventsKeys, type Events, type EventsMap } from "./shared/ipcEvents";
import type { IInitialContent } from "./shared/models/dataInterfaces";
import type { LocalizationSnapshot } from "./i18n";
import { MockTransport } from "./transport/mock";
import { TauriTransport } from "./transport/tauri";

export type TransportEventSink = <K extends keyof Events>(name: K, payload: EventsMap[K]) => void;

export interface Transport {
	/** What `window.actions` is bound to. */
	readonly actions: Actions;
	/** True inside Tauri, where a drop of files comes without `File` objects. */
	readonly isNative: boolean;
	/** Starts delivering the events of the application to the sink. */
	start(sink: TransportEventSink): Promise<void>;
	stop(): Promise<void>;
	/** Everything the window needs when it loads. */
	getInitialContent(): Promise<IInitialContent>;
	/** The dictionary of the saved language. */
	getLocalization(): Promise<LocalizationSnapshot>;
}

/**
 * Binds a transport to the window: creates `window.events`, one event per name of the
 * contract, routes everything the transport sends to the matching one, and exposes its
 * actions as `window.actions`. Has to run before any element connects.
 */
export async function installTransport(transport: Transport): Promise<void> {
	const raisers = new Map<keyof Events, Event<unknown>>();
	const events = {} as Events;
	for (const name of eventsKeys) {
		const raiser = new Event<EventsMap[typeof name]>();
		raisers.set(name, raiser as unknown as Event<unknown>);
		events[name] = raiser.expose() as ExposedEvent<never>;
	}
	window.events = events;
	window.actions = transport.actions;
	await transport.start((name, payload) => {
		raisers.get(name)?.raise(payload);
	});
}

/** The actions of the contract a transport leaves out (none for a complete one). */
export function missingActions(actions: Partial<Actions>): Array<keyof Actions> {
	return actionsKeys.filter(name => typeof actions[name] !== "function");
}

function isTauri(): boolean {
	return "__TAURI_INTERNALS__" in window;
}

/** Asks for a transport in Tauri. The Tauri packages are loaded here and only here, so a
 * window outside Tauri never pulls them in. */
export async function createTauriTransport(): Promise<Transport> {
	const [core, event, windowApi, webviewApi] = await Promise.all([
		import("@tauri-apps/api/core"),
		import("@tauri-apps/api/event"),
		import("@tauri-apps/api/window"),
		import("@tauri-apps/api/webview"),
	]);
	return new TauriTransport({
		invoke: core.invoke,
		listen: event.listen,
		getWindow: () => windowApi.getCurrentWindow(),
		getWebview: () => webviewApi.getCurrentWebview(),
	});
}

/**
 * The transport for where the page runs: the Tauri one inside the application, and the mock
 * in a browser (`npm run dev`), with a library to look at and a clock that runs. `?transport=mock`
 * forces the mock inside Tauri as well.
 */
export async function createDefaultTransport(): Promise<Transport> {
	const forced = new URLSearchParams(window.location.search).get("transport");
	if (isTauri() && forced !== "mock") return createTauriTransport();
	return new MockTransport({ simulatePlayback: true });
}

export { MockTransport } from "./transport/mock";
export type { MockSeedGroup, MockSeedNode, MockSeedSound, MockSeedSoundboard, MockTransportOptions } from "./transport/mock";
export { TauriTransport };
export { NativeDropBridge, toNativeDropEvent } from "./transport/nativeDrop";
export type { NativeDropEvent, NativeDropPosition } from "./transport/nativeDrop";
export { bootstrapCommands, commandNames, createCommandActions } from "./transport/commands";
export type { Invoke } from "./transport/commands";
