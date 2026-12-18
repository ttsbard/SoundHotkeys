/**
 * The transport inside the Tauri webview.
 *
 * The actions go to the backend as Tauri commands (`invoke`), the events of the backend arrive
 * through `listen`, and the window is asked through Tauri's window and webview API: closing,
 * maximizing and zooming are the window's own business, the backend does not implement them.
 */

import type { IInitialContent } from "../shared/models/dataInterfaces";
import type { Events, EventsMap } from "../shared/ipcEvents";
import type { LocalizationSnapshot } from "../i18n";
import type { Transport, TransportEventSink } from "../transport";
import { backendEvents, bootstrapCommands, createCommandActions, Invoke } from "./commands";
import { NativeDropBridge, toNativeDropEvent } from "./nativeDrop";
import { withRetry } from "../shared/retry";

/** What the drag-drop listener of a Tauri webview delivers. */
export interface DragDropPayload {
	type: "enter" | "over" | "drop" | "leave";
	paths?: string[];
	/** Physical pixels. */
	position?: { x: number; y: number };
}

/** The part of Tauri's `Window` the transport uses. */
export interface TauriWindowLike {
	minimize(): Promise<void>;
	toggleMaximize(): Promise<void>;
	startDragging(): Promise<void>;
	isMaximized(): Promise<boolean>;
	onResized(handler: () => void): Promise<() => void>;
	onFocusChanged(handler: (event: { payload: boolean }) => void): Promise<() => void>;
}

/** The part of Tauri's `Webview` the transport uses. */
export interface TauriWebviewLike {
	setZoom(scaleFactor: number): Promise<void>;
	onDragDropEvent(handler: (event: { payload: DragDropPayload }) => void): Promise<() => void>;
}

/** What the transport needs from `@tauri-apps/api`. It is passed in, so that a window that is
 * not inside Tauri never loads the package. */
export interface TauriApi {
	invoke: Invoke;
	listen: (event: string, handler: (event: { payload: unknown }) => void) => Promise<() => void>;
	getWindow: () => TauriWindowLike;
	getWebview: () => TauriWebviewLike;
}

const minZoom = 0.2;
const maxZoom = 2;

function limitZoom(value: number): number {
	return Math.min(maxZoom, Math.max(minZoom, value));
}

function isInitialContent(value: unknown): value is IInitialContent {
	return typeof value === "object" && value !== null
		&& typeof (value as Partial<IInitialContent>).settings === "object"
		&& Array.isArray((value as Partial<IInitialContent>).soundboards);
}

export class TauriTransport implements Transport {
	readonly isNative = true;
	readonly actions: Transport["actions"];

	private sink: TransportEventSink = () => undefined;
	private readonly unlisteners: Array<() => void> = [];
	private readonly dropBridge = new NativeDropBridge();
	private lastMaximized: boolean | null = null;
	/** The zoom factor the webview was last set to. A webview starts at 100%, and Tauri has
	 * no way to read the factor back: the transport keeps the one it set — or, until one is,
	 * the one the window was made with (`window.rs` sets it before the page loads), which the
	 * first content says with the settings. */
	private zoomFactor = 1;

	constructor(private readonly api: TauriApi) {
		this.actions = {
			...createCommandActions(api.invoke),
			minimize: () => { void api.getWindow().minimize(); },
			toggleMaximizedState: () => { void api.getWindow().toggleMaximize(); },
			startWindowDrag: () => { void api.getWindow().startDragging(); },
			zoomIncrement: value => { void this.changeZoom(current => limitZoom(current + value)); },
			zoomSet: value => { void this.changeZoom(() => limitZoom(value)); },
			zoomGet: () => Promise.resolve(this.zoomFactor),
			zoomReset: () => { void this.changeZoom(() => 1); },
		};
	}

	async start(sink: TransportEventSink): Promise<void> {
		this.sink = sink;

		for (const name of backendEvents) {
			this.unlisteners.push(await this.api.listen(name, event => {
				sink(name, event.payload as EventsMap[typeof name]);
			}));
		}

		const tauriWindow = this.api.getWindow();
		this.unlisteners.push(await tauriWindow.onResized(() => { void this.reportWindowState(); }));
		this.unlisteners.push(await tauriWindow.onFocusChanged(event => sink("windowFocusChanged", event.payload)));
		this.unlisteners.push(await this.api.getWebview().onDragDropEvent(({ payload }) => {
			this.dropBridge.handle(toNativeDropEvent(payload, window.devicePixelRatio));
		}));
		await this.reportWindowState();
	}

	async stop(): Promise<void> {
		for (const unlisten of this.unlisteners.splice(0)) unlisten();
	}

	/** The snapshot of the backend's state. Asked for again while the backend is still setting
	 * up: the window can load before the setup callback registered the state. */
	async getInitialContent(): Promise<IInitialContent> {
		const content = await withRetry(() => this.api.invoke(bootstrapCommands.getInitialContent));
		if (!isInitialContent(content)) throw new Error("The backend returned an invalid initial content.");
		// The window was made with the zoom that is saved: the shortcuts step on from it.
		const zoomFactor = content.settings.zoomFactor;
		if (zoomFactor !== undefined) this.zoomFactor = limitZoom(zoomFactor);
		return content;
	}

	async getLocalization(): Promise<LocalizationSnapshot> {
		return await this.api.invoke(bootstrapCommands.getLocalization) as LocalizationSnapshot;
	}

	private async reportWindowState(): Promise<void> {
		const maximized = await this.api.getWindow().isMaximized();
		if (maximized === this.lastMaximized) return;
		this.lastMaximized = maximized;
		this.sink("windowStateChanged", maximized ? "maximized" : "restored");
	}

	/** Sets the zoom factor of the webview and tells the interface, which is what the slider
	 * and the Ctrl +/- shortcuts stay in step with. */
	private async changeZoom(target: (current: number) => number): Promise<void> {
		const factor = target(this.zoomFactor);
		this.zoomFactor = factor;
		await this.api.getWebview().setZoom(factor);
		this.sink("zoomFactorChanged", factor);
	}
}

/** The names of the events the transport raises on its own, from the Tauri window API. */
export type WindowEventName = Exclude<keyof Events, (typeof backendEvents)[number]>;
