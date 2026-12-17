/**
 * Files dragged from the desktop into the window.
 *
 * Tauri intercepts those drops: the webview gets their paths and the cursor position through
 * `onDragDropEvent`, and no HTML drag event. The drop areas of the interface are written
 * against HTML drag events (`dragenter`, `dragover`, `dragleave`, `drop` with a position), so
 * the bridge replays the native report as those events on the element under the cursor, with
 * the paths attached to the `drop`.
 */

import { deliverDropPaths } from "../shared/drop";

export type NativeDropKind = "enter" | "over" | "drop" | "leave";

/** A position in CSS pixels, what `clientX` / `clientY` are in. Tauri reports physical pixels. */
export interface NativeDropPosition {
	x: number;
	y: number;
}

/** What `onDragDropEvent` of `@tauri-apps/api/webview` delivers, with the position already in
 * CSS pixels and absent where Tauri sends none. */
export type NativeDropEvent =
	| { type: "enter"; paths: string[]; position: NativeDropPosition }
	| { type: "over"; position: NativeDropPosition }
	| { type: "drop"; paths: string[]; position: NativeDropPosition }
	| { type: "leave" };

export function toNativeDropEvent(payload: { type: NativeDropKind; paths?: string[]; position?: { x: number; y: number } }, devicePixelRatio = 1): NativeDropEvent {
	switch (payload.type) {
		case "enter":
		case "drop":
			return { type: payload.type, paths: payload.paths ?? [], position: cssPosition(payload.position, devicePixelRatio) };
		case "over":
			return { type: "over", position: cssPosition(payload.position, devicePixelRatio) };
		case "leave":
			return { type: "leave" };
	}
}

function cssPosition(position: { x: number; y: number } | undefined, devicePixelRatio: number): NativeDropPosition {
	const scale = devicePixelRatio > 0 ? devicePixelRatio : 1;
	return { x: (position?.x ?? 0) / scale, y: (position?.y ?? 0) / scale };
}

type DragEventType = "dragenter" | "dragover" | "dragleave" | "drop";

export class NativeDropBridge {
	private lastTarget: Element | null = null;

	constructor(private readonly doc: Document = document) {}

	/** Replays one native report. */
	handle(event: NativeDropEvent): void {
		const position = event.type === "leave" ? null : event.position;
		const target = position ? this.elementAt(position) : null;

		switch (event.type) {
			case "enter":
			case "over": {
				if (target !== this.lastTarget) {
					// Like a browser: the element that is entered is announced before the one
					// that is left. The drop areas count both to tell a move inside them from a departure.
					if (target) this.dispatch(target, "dragenter", position!);
					if (this.lastTarget) this.dispatch(this.lastTarget, "dragleave", position);
					this.lastTarget = target;
				}
				if (target && event.type === "over") this.dispatch(target, "dragover", position!);
				break;
			}
			case "drop": {
				if (target) this.dispatch(target, "drop", position!, event.paths);
				this.lastTarget = null;
				break;
			}
			case "leave": {
				if (this.lastTarget) this.dispatch(this.lastTarget, "dragleave", this.lastPosition);
				this.lastTarget = null;
				break;
			}
		}
		if (position) this.lastPosition = position;
	}

	private lastPosition: NativeDropPosition = { x: 0, y: 0 };

	private elementAt(position: NativeDropPosition): Element | null {
		return this.doc.elementFromPoint(position.x, position.y);
	}

	/** Dispatches a drag event on the element. It bubbles, as a browser's does, so the drop
	 * areas that contain the element receive it. The paths of a drop travel with the event:
	 * they are attached before it is delivered, since its handlers read them as it arrives. */
	private dispatch(target: Element, type: DragEventType, position: NativeDropPosition | null, paths?: readonly string[]): DragEvent {
		const at = position ?? { x: 0, y: 0 };
		const init: EventInit & { clientX?: number; clientY?: number } = { bubbles: true, cancelable: true, composed: true };
		let event: DragEvent;
		if (typeof DragEvent === "function") {
			event = new DragEvent(type, {
				...init,
				clientX: at.x,
				clientY: at.y,
				// The handlers only read the drop effect off it; the paths travel with the event.
				dataTransfer: typeof DataTransfer === "function" ? new DataTransfer() : null,
			});
		} else {
			// No drag events in this document (jsdom): the position is set on a plain event.
			const plain = new Event(type, init);
			Object.defineProperties(plain, { clientX: { value: at.x }, clientY: { value: at.y } });
			event = plain as DragEvent;
		}
		if (paths) deliverDropPaths(event, paths);
		target.dispatchEvent(event);
		return event;
	}
}
