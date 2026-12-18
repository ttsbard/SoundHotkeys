import { t } from "../../i18n";
import ConfirmModal from "../modals/confirmModal";

export function sameKeySequence(a: readonly number[], b: readonly number[]): boolean {
	return a.length === b.length && a.every((key, i) => key === b[i]);
}

/** Asks whether to close an editor modal when it still holds unsaved edits. */
export async function confirmDiscardChanges(): Promise<boolean> {
	return new ConfirmModal(
		t("modal.discard.title"),
		t("modal.discard.confirm"),
		t("modal.discard.action"),
	).ask();
}
