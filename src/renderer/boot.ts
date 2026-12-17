/**
 * Brings the window up.
 *
 * The transport is bound first, on its own: the elements reach for `window.events` the moment
 * they are upgraded, and the interface is what registers them. So the interface is loaded
 * here, after `window.actions` and `window.events` exist. In Tauri they are the backend; in a
 * browser the mock, with a library to look at.
 */

import { createDefaultTransport, installTransport } from "../transport";
import type { Transport } from "../transport";

/** Starts the window on a transport: the one of where the page runs, or the one given. */
export async function boot(createTransport: () => Promise<Transport> = createDefaultTransport): Promise<void> {
	const transport = await createTransport();
	await installTransport(transport);
	const { start } = await import("./index");
	await start(transport);
}
