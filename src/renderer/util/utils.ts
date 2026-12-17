import { dropPathsOf } from "../../shared/drop";
import { t } from "../../i18n";

/** A key cap as the messages with keys in them take it: a node, so that a translation only
 * says where the key goes and the key is never markup. */
export function keyCap(text: string): HTMLElement {
	const cap = document.createElement("kbd");
	cap.textContent = text;
	return cap;
}

export default class Utils {
	static volumeLabelGenerator = (v: number): string => t("volume.label", { percent: Math.ceil(v * 100) });

	static getElementIndex(element: Element, filter?: (element: Element) => boolean): number {
		let i = 0;
		while (element.previousElementSibling != null) {
			element = element.previousElementSibling;
			if (filter && !filter(element)) continue;
			++i;
		}
		return i;
	}

	/**
	 * The paths of the files of a drop. Files dragged from the desktop come without `File`
	 * objects: the transport hands their paths over with the event it delivers the drop as
	 * (`transport/nativeDrop.ts`).
	 */
	static getDropFilePaths(e: DragEvent): string[] {
		return [...(dropPathsOf(e) ?? [])];
	}

	static getTimeString(seconds: number): string {
		const ms = seconds * 1000;
		const iso = new Date(ms).toISOString();
		if (seconds < 3600) return iso.slice(14, 19);
		else return iso.slice(11, 19);
	}

	/** The paths of a drop that are sound files, null when there is nothing to add. */
	static async getValidSoundPaths(e: DragEvent): Promise<string[] | null> {
		const paths = Utils.getDropFilePaths(e);
		if (paths.length < 1) return null;

		const validPaths = await window.actions.getValidSoundPaths(paths);

		if (validPaths.length <= 0) return null;
		return validPaths;
	}
}
