import type { MessageKey } from "../i18n";
import type { ISettingsData } from "./models/dataInterfaces";

export const actionNames = [
	"stopSounds",
	"playRandomSound",
	"toggleKeybinds",
	"toggleSoundOverlap",
	"toggleSoundLooping",
] as const;

export type ActionName = (typeof actionNames)[number];

type ActionDefaults = { [P in ActionName]: boolean | null; }
/** What an action is called in the interface: a message key, translated when it is shown. */
type ActionMessageKeys = { [P in ActionName]: MessageKey; }

export function isAction(name: string): name is ActionName {
	return actionNames.includes(name as ActionName);
}

export const actionMessageKeys: ActionMessageKeys = {
	stopSounds: "quickActions.stopSounds",
	playRandomSound: "quickActions.playRandomSound",
	toggleKeybinds: "quickActions.keybinds",
	toggleSoundLooping: "quickActions.loopSounds",
	toggleSoundOverlap: "quickActions.overlapSounds"
};

/** The rows of the settings form that bind the hotkey of an action. A whole phrase each: a
 * translated name is never combined with a translated prefix. */
export const actionHotkeyMessageKeys: ActionMessageKeys = {
	stopSounds: "settings.quickActions.stopSounds",
	playRandomSound: "settings.quickActions.playRandomSound",
	toggleKeybinds: "settings.quickActions.toggleKeybinds",
	toggleSoundLooping: "settings.quickActions.toggleSoundLooping",
	toggleSoundOverlap: "settings.quickActions.toggleSoundOverlap"
};

export const actionDefaults: ActionDefaults = {
	stopSounds: null,
	playRandomSound: null,
	toggleKeybinds: true,
	toggleSoundLooping: false,
	// Off: a new launch stops what is playing unless the user turns the overlap on.
	toggleSoundOverlap: false,
};

/** Whether an action is on. An action the profile has no flag for is at its default. */
export function actionState(settings: Pick<ISettingsData, "quickActionStates">, name: ActionName): boolean {
	return settings.quickActionStates[name] ?? actionDefaults[name] ?? false;
}

/** The hotkey of an action: empty when it has none. */
export function actionKeys(settings: Pick<ISettingsData, "quickActionKeys">, name: ActionName): number[] {
	return settings.quickActionKeys[name] ?? [];
}
