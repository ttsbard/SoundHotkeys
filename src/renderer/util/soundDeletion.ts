import { t, tDom } from "../../i18n";
import ConfirmModal from "../modals/confirmModal";

/** Whether the confirmation dialog of a sound deletion is up: a second request while it
 * opens is read as a cancel, never as a second question. */
let soundConfirmationOpen = false;

/** Shared gate for every path that deletes a sound: one confirmation dialog names the
 * sound and, when the path knows it, the group it is deleted from. Resolves true when
 * the deletion may proceed. Cancelling (the button, Escape or the dimmer) changes
 * nothing. The audio file on disk is never removed; the record is deleted everywhere,
 * for a sound lives in one place. */
export async function confirmSoundDeletion(sound: { name: string }, groupName?: string): Promise<boolean> {
	// One question at a time: a second click while the dialog is still opening must not
	// queue a second dialog behind the first one. It is read as a cancel, so the first
	// dialog alone answers the deletion.
	if (soundConfirmationOpen) return false;
	soundConfirmationOpen = true;
	try {
		// The name of the sound and of the group is the user's own text, shown as it is.
		const name = document.createElement("b");
		name.textContent = sound.name;
		let text: DocumentFragment;
		if (groupName !== undefined) {
			const group = document.createElement("b");
			group.textContent = groupName;
			text = tDom("cards.deleteSound.confirmGroup", { name, group });
		} else {
			text = tDom("cards.deleteSound.confirm", { name });
		}
		const modal = new ConfirmModal(t("cards.deleteSound.title"), text, t("common.delete"));
		return await modal.ask();
	} finally {
		soundConfirmationOpen = false;
	}
}
