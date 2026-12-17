import { t, tDom } from "../../i18n";
import { IImportCleanupFailure } from "../../shared/models/dataInterfaces";
import MessageModal from "./messageModal";

/** Tells which original files an import that was saved had to keep, and why. Shown as a
 * warning: the sounds are in the library, only their move is not complete. */
export default function showSourceCleanupFailures(failures: IImportCleanupFailure[]): void {
	// A list built as nodes: a reason is the system's own text, shown as it is.
	const content = document.createElement("div");
	content.append(tDom("sounds.cleanupFailed.text", {}));
	const list = document.createElement("ul");
	for (const failure of failures) {
		const item = document.createElement("li");
		item.textContent = `${failure.sourcePath} — ${failure.reason}`;
		list.append(item);
	}
	content.append(list);
	void new MessageModal(t("sounds.cleanupFailed.title"), content, false).open();
}
