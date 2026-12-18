import { plural, t, tDom } from "../../i18n";
import ConfirmModal from "../modals/confirmModal";

/** Current number of entries in the group's subtree: its direct children plus,
for every nested group, all of its own entries (deleting a group removes the
whole subtree). Reads the live composition instead of a cached progress view. */
async function countEntriesRecursive(groupUuid: string): Promise<number> {
	const items = await window.actions.getContainerItems(groupUuid);
	let count = 0;
	for (const item of items) {
		count += 1;
		if (item.data.isGroup) count += await countEntriesRecursive(item.data.uuid);
	}
	return count;
}

/** Whether the confirmation dialog of a group deletion is up: a second request while it
 * opens is read as a cancel, never as a second question. */
let groupConfirmationOpen = false;

/** Shared gate for every path that deletes a group: counts the current contents
(nested entries included) and, for a non-empty group, shows a single
confirmation dialog. Resolves true when the deletion may proceed. Cancelling
changes nothing. The audio files on disk are never removed. */
export async function confirmGroupDeletion(group: { uuid: string, name: string }): Promise<boolean> {
	const totalCount = await countEntriesRecursive(group.uuid);
	if (totalCount <= 0) return true;
	// One question at a time: a second click while the dialog is still opening must not
	// queue a second dialog behind the first one. It is read as a cancel, so the first
	// dialog alone answers the deletion.
	if (groupConfirmationOpen) return false;
	groupConfirmationOpen = true;
	try {
		// Built as nodes: the name of the group is the user's own text and is shown as it is.
		const name = document.createElement("b");
		name.textContent = group.name;
		const text = tDom("groups.delete.confirm", { name, entries: plural("groups.delete.entries", totalCount) });
		const modal = new ConfirmModal(t("groups.delete.title"), text, t("common.delete"));
		return await modal.ask();
	} finally {
		groupConfirmationOpen = false;
	}
}

/** Shared gate for every path that ungroups a group: shows a single confirmation
 * dialog before dissolving the group wrapper. */
export async function confirmGroupUngroup(group: { name: string }): Promise<boolean> {
	if (groupConfirmationOpen) return false;
	groupConfirmationOpen = true;
	try {
		const name = document.createElement("b");
		name.textContent = group.name;
		const text = tDom("groups.ungroup.confirm", { name });
		const modal = new ConfirmModal(t("groups.ungroup.title"), text, t("group.ungroup"));
		return await modal.ask();
	} finally {
		groupConfirmationOpen = false;
	}
}
