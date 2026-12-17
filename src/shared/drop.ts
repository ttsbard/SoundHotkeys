/**
 * The files of a drop that comes from the desktop.
 *
 * Tauri reports a drop of files as an event with their paths, not as `File` objects: the
 * transport delivers it to the page as a DOM event and hands the paths over with that event,
 * so the drop areas keep reading them from the event they were given.
 */

const pathsByEvent = new WeakMap<Event, readonly string[]>();

/** Attaches the paths of a drop to the event that delivers it. */
export function deliverDropPaths(event: Event, paths: readonly string[]): void {
	pathsByEvent.set(event, paths);
}

/** The paths of the drop the event delivers, or undefined for a drop that carries `File`s. */
export function dropPathsOf(event: Event): readonly string[] | undefined {
	return pathsByEvent.get(event);
}
