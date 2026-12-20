import { t } from "../../i18n";
import Keys from "../../shared/keys";
import { IBaseData } from "../../shared/models/dataInterfaces";
import { actionState, actionKeys, actionMessageKeys, actionNames, type ActionName } from "../../shared/quickActions";

export type HotkeyOwner =
	| { kind: "playable", uuid: string, name: string, where: string }
	| { kind: "soundboard", uuid: string, name: string }
	| { kind: "quickAction", action: ActionName, name: string };

/** What a form is editing, and is never in conflict with itself: a playable or a soundboard
 * by its uuid, a quick action by its name. */
export type HotkeyExclusion =
	| { kind: "playable" | "soundboard", uuid: string }
	| { kind: "quickAction", action: ActionName };

/** The bindings `keys` are taken by: everything bound to the same combination, but the item
 * being edited. Soundboards are read with what sits inside them, one container at a time; the
 * quick actions come from `draftQuickActionKeys` when a form holds edits of its own (the
 * settings form), and from the saved settings otherwise. The push-to-talk keys are no trigger
 * hotkey and take part in nothing. */
export async function findHotkeyConflicts(
	keys: number[],
	exclude: HotkeyExclusion,
	draftQuickActionKeys?: Partial<Record<ActionName, number[]>>,
): Promise<HotkeyOwner[]> {
	if (keys.length === 0) return [];
	const settings = await window.actions.getSettings();
	const enabled = actionState(settings, "toggleKeybinds");
	const owners: HotkeyOwner[] = [];

	for (const soundboard of enabled ? await window.actions.getSoundboards() : []) {
		if (exclude.kind !== "soundboard" || exclude.uuid !== soundboard.uuid) {
			if (takes(keys, soundboard.keys)) {
				owners.push({ kind: "soundboard", uuid: soundboard.uuid, name: soundboard.name });
			}
		}
		owners.push(...await conflictsInside(soundboard, keys, exclude));
	}

	const saved = draftQuickActionKeys ?? settings.quickActionKeys;
	for (const action of actionNames) {
		if (!enabled && action !== "toggleKeybinds") continue;
		if (exclude.kind === "quickAction" && exclude.action === action) continue;
		if (takes(keys, actionKeys({ quickActionKeys: saved }, action))) {
			owners.push({ kind: "quickAction", action, name: t(actionMessageKeys[action]) });
		}
	}
	return owners;
}

/** Whether a binding holds the same combination, whichever way round the keys sit. */
function takes(keys: number[], bound: number[]): boolean {
	return bound.length > 0 && Keys.equals(keys, bound);
}

/** The playables of a soundboard that hold the combination, the groups inside it included.
 * The children of a group are read only when the group is reached: the tree is walked with a
 * queue, and a uuid that comes twice (the library must not hold a cycle, but a profile that
 * was edited elsewhere may) is taken in once. The item being edited is skipped, its children
 * are not: a group bound to what its own sound is bound to is a conflict all the same. */
async function conflictsInside(
	soundboard: { uuid: string, name: string },
	keys: number[],
	exclude: HotkeyExclusion,
): Promise<HotkeyOwner[]> {
	const owners: HotkeyOwner[] = [];
	const seen = new Set<string>([soundboard.uuid]);
	const queue = (await window.actions.getContainerItems(soundboard.uuid)).map(item => item.data);
	while (queue.length > 0) {
		const data: IBaseData = queue.shift()!;
		if (seen.has(data.uuid)) continue;
		seen.add(data.uuid);
		if (!(exclude.kind === "playable" && exclude.uuid === data.uuid) && takes(keys, data.keys)) {
			owners.push({ kind: "playable", uuid: data.uuid, name: data.name, where: soundboard.name });
		}
		if (data.isGroup) queue.push(...(await window.actions.getContainerItems(data.uuid)).map(item => item.data));
	}
	return owners;
}
