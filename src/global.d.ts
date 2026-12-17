import type { Actions } from "./shared/ipcActions";
import type { Events } from "./shared/ipcEvents";

declare global {
	interface Window {
		/** The requests to the application, bound by the transport when the window starts
		 * (`src/transport.ts`). */
		actions: Actions;
		/** The events of the application. A handler receives the payload of the event. */
		events: Events;
	}
}

export {};
