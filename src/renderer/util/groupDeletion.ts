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

/** Shared gate for every path that deletes a group: counts the current contents
(nested entries included) and, for a non-empty group, shows a single
confirmation dialog. Resolves true when the deletion may proceed. Cancelling
changes nothing. The audio files on disk are never removed. */
export async function confirmGroupDeletion(group: { uuid: string, name: string }): Promise<boolean> {
	const totalCount = await countEntriesRecursive(group.uuid);
	if (totalCount <= 0) return true;
	// Built as nodes: the name of the group is the user's own text and is shown as it is.
	const name = document.createElement("b");
	name.textContent = group.name;
	const text = tDom("groups.delete.confirm", { name, entries: plural("groups.delete.entries", totalCount) });
	const modal = new ConfirmModal(t("groups.delete.title"), text, t("common.delete"));
	return modal.ask();
}
