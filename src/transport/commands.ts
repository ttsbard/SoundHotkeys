/**
 * The Tauri commands of the actions, apart from the window ones.
 *
 * This is the contract the `#[tauri::command]`s of the backend implement. A command is named
 * after its action in snake_case, and takes the arguments of the action under their names in
 * camelCase (Tauri matches them to the snake_case parameters of Rust). An argument the action
 * leaves out arrives as absent, so it is an `Option<...>` on the Rust side; a result comes
 * back as JSON, so a `Map` on the wire is an object and a path is a string.
 */

import type { IAddSoundsResult, INameNode, IPlayableArgs, KeyRecordingSession, UpdaterState } from "../shared/interfaces";
import type { Actions } from "../shared/ipcActions";
import type { Events } from "../shared/ipcEvents";
import type {
	AudioDeviceInfo, IGroupData, ISettingsData, ISoundData, ISoundboardData, IUnfinishedImport,
	SoundsTransferPrepareInfo, SoundsTransferResult, StorageInfo,
} from "../shared/models/dataInterfaces";
import type { UpdateInstallProgressDto, UpdateStatusDto } from "../shared/updates";
import { describeCommandError } from "../ipc/commandError";

export type Invoke = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

/** The actions that are the window's own business: Tauri's window and webview APIs answer
 * them, the backend is not asked. The × of the title bar is not one of them: what it does is
 * the setting's, and the backend says it (`closeMainWindow`). */
export type WindowActionName = "minimize" | "toggleMaximizedState" | "startWindowDrag"
	| "zoomIncrement" | "zoomSet" | "zoomGet" | "zoomReset";

export type CommandActions = Omit<Actions, WindowActionName>;

/** The command of every action that reaches the backend: what `src-tauri` registers. */
export const commandNames = {
	addSounds: "add_sounds",
	saveSoundboards: "save_soundboards",
	getUnfinishedImports: "get_unfinished_imports",
	cancelUnfinishedImport: "cancel_unfinished_import",
	editPlayable: "edit_playable",
	copyOrMovePlayable: "copy_or_move_playable",
	deletePlayable: "delete_playable",
	getSoundDataFromPaths: "get_sound_data_from_paths",
	getValidSoundPaths: "get_valid_sound_paths",
	getPlayableRoot: "get_playable_root",
	getPlayable: "get_playable",
	getContainerItems: "get_container_items",
	getContainerNames: "get_container_names",
	createGroup: "create_group",
	ungroupGroup: "ungroup_group",
	createEmptyGroup: "create_empty_group",
	resetGroupProgress: "reset_group_progress",
	getSoundboard: "get_soundboard",
	getNewSoundboard: "get_new_soundboard",
	addSoundboard: "add_soundboard",
	moveSoundboard: "move_soundboard",
	deleteSoundboard: "delete_soundboard",
	editSoundboard: "edit_soundboard",
	setCurrentSoundboard: "set_current_soundboard",
	getCurrentSoundboard: "get_current_soundboard",
	getSoundboards: "get_soundboards",
	getInitialSoundboardIndex: "get_initial_soundboard_index",
	sortSoundboard: "sort_soundboard",
	flagChangelogViewed: "flag_changelog_viewed",
	installUpdate: "install_update",
	quitApp: "quit_app",
	// The × of the title bar: the tray or the end, as `closeAction` says.
	close: "close_main_window",
	checkUpdate: "check_update",
	setMainDevice: "set_main_device",
	setSecondaryDevice: "set_secondary_device",
	getAudioDevices: "list_output_devices",
	setDeviceVolumeLive: "update_device_volume",
	getSettings: "get_settings",
	saveSettings: "save_settings",
	shouldShowChangelog: "should_show_changelog",
	executeQuickAction: "execute_quick_action",
	openRepo: "open_repo",
	openFeedback: "open_feedback",
	browseSounds: "browse_sounds",
	browseFolder: "browse_folder",
	getNameFromPath: "get_name_from_path",
	getDefaultMovePath: "get_default_move_path",
	parsePath: "parse_path",
	revealInExplorer: "reveal_in_explorer",
	startKeyRecordingSession: "start_key_recording_session",
	stopKeyRecordingSession: "stop_key_recording_session",
	setTextInputActive: "set_text_input_active",
	getNewsHtml: "get_news_html",
	getVersion: "get_version",
	flushCompleted: "flush_completed",
	play: "play",
	stop: "stop",
	stopAll: "stop_all",
	seek: "seek",
	updatesGetStatus: "updates_get_status",
	updatesCheckNow: "updates_check_now",
	updatesSetSchedule: "updates_set_schedule",
	updatesDismiss: "updates_dismiss",
	updatesInstallStart: "updates_install_start",
	updatesInstallCancel: "updates_install_cancel",
	openRelease: "open_release",
	getStorageInfo: "get_storage_info",
	openConfigFolder: "open_config_folder",
	openSoundsFolder: "open_sounds_folder",
	prepareSoundsTransfer: "prepare_sounds_transfer",
	transferSounds: "transfer_sounds",
} as const satisfies Record<keyof CommandActions, string>;

/** The commands that load the window. No element calls them, so they are not in `Actions`. */
export const bootstrapCommands = {
	getInitialContent: "get_initial_content",
	getLocalization: "get_localization",
} as const;

/** The events the backend emits: `AppEvent::name()` of `crates/ms-core/src/ports.rs`. An event
 * is emitted under its name, with its payload on its own. The three events missing here are
 * the window's own (`TauriTransport` raises them from the Tauri window API). `flushRequested`
 * is sent to the window from the shell itself (`window.rs`), not through the core thread. */
export const backendEvents = [
	"keybindsStateChanged", "overlapSoundsStateChanged", "loopSoundsChanged", "settingsChanged",
	"playablesAdded", "playableChanged", "playableRemoved", "soundsAddFailed", "groupProgressChanged",
	"soundboardAdded", "soundboardChanged", "soundboardRemoved", "containerSorted",
	"keyRecordingProgress", "currentSoundboardChanged", "flushRequested",
	"updateStatusChanged", "updateInstallProgress", "soundsTransferProgress",
	"play", "stop", "playing", "notPlaying", "playError", "playbackEvent",
] as const satisfies readonly (keyof Events)[];

/** Binds the command actions to an `invoke`. */
export function createCommandActions(invoke: Invoke): CommandActions {
	const names = commandNames;
	const call = <T>(command: string, args?: Record<string, unknown>): Promise<T> =>
		invoke(command, args) as Promise<T>;
	/** An action that returns nothing: a failure of it is a thing for the console. */
	const fire = (command: string, args?: Record<string, unknown>): void => {
		void call<void>(command, args).catch(error => console.warn(describeCommandError(error)));
	};

	return {
		addSounds: (playables, destinationId, moveFile, startIndex, operationId) =>
			call<IAddSoundsResult>(names.addSounds, { playables, destinationId, moveFile, startIndex, operationId }),
		saveSoundboards: () => call<void>(names.saveSoundboards),
		getUnfinishedImports: () => call<IUnfinishedImport[]>(names.getUnfinishedImports),
		cancelUnfinishedImport: operationId => call<void>(names.cancelUnfinishedImport, { operationId }),
		editPlayable: data => call<void>(names.editPlayable, { data }),
		copyOrMovePlayable: (uuid, destinationId, move, destinationIndex) =>
			call<void>(names.copyOrMovePlayable, { uuid, destinationId, move, destinationIndex }),
		deletePlayable: uuid => call<void>(names.deletePlayable, { uuid }),
		getSoundDataFromPaths: paths => call<ISoundData[]>(names.getSoundDataFromPaths, { paths }),
		getValidSoundPaths: paths => call<string[]>(names.getValidSoundPaths, { paths }),
		getPlayableRoot: uuid => call<ISoundboardData | undefined>(names.getPlayableRoot, { uuid }),
		getPlayable: uuid => call<IPlayableArgs | undefined>(names.getPlayable, { uuid }),
		getContainerItems: uuid => call<IPlayableArgs[]>(names.getContainerItems, { uuid }),
		getContainerNames: uuid => call<INameNode[]>(names.getContainerNames, { uuid }),
		createGroup: (mainUuid, secondUuid, copy) => call<void>(names.createGroup, { mainUuid, secondUuid, copy }),
		ungroupGroup: groupUuid => call<void>(names.ungroupGroup, { groupUuid }),
		createEmptyGroup: (soundboardUuid, name, mode) =>
			call<IGroupData>(names.createEmptyGroup, { soundboardUuid, name, mode }),
		resetGroupProgress: groupUuid => call<void>(names.resetGroupProgress, { groupUuid }),

		getSoundboard: uuid => call<{ soundboard: ISoundboardData, isAlone: boolean }>(names.getSoundboard, { uuid }),
		getNewSoundboard: () => call<ISoundboardData>(names.getNewSoundboard),
		addSoundboard: soundboard => call<void>(names.addSoundboard, { soundboard }),
		moveSoundboard: (uuid, destinationIndex) => call<void>(names.moveSoundboard, { uuid, destinationIndex }),
		deleteSoundboard: uuid => call<void>(names.deleteSoundboard, { uuid }),
		editSoundboard: soundboard => call<void>(names.editSoundboard, { soundboard }),
		setCurrentSoundboard: uuid => fire(names.setCurrentSoundboard, { uuid }),
		getCurrentSoundboard: () => call<ISoundboardData | undefined>(names.getCurrentSoundboard),
		getSoundboards: () => call<ISoundboardData[]>(names.getSoundboards),
		getInitialSoundboardIndex: () => call<number>(names.getInitialSoundboardIndex),
		sortSoundboard: uuid => call<void>(names.sortSoundboard, { uuid }),

		flagChangelogViewed: () => fire(names.flagChangelogViewed),
		installUpdate: () => fire(names.installUpdate),
		quitApp: () => fire(names.quitApp),
		// The × of the title bar: the tray or the end, as `closeAction` says.
		close: () => fire(names.close),
		checkUpdate: () => call<UpdaterState>(names.checkUpdate),

		setMainDevice: (id, volume) => fire(names.setMainDevice, { id, volume }),
		setSecondaryDevice: (id, volume) => fire(names.setSecondaryDevice, { id, volume }),
		getAudioDevices: () => call<AudioDeviceInfo[]>(names.getAudioDevices),
		setDeviceVolumeLive: (device, volume) => fire(names.setDeviceVolumeLive, { device, volume }),

		getSettings: () => call<ISettingsData>(names.getSettings),
		saveSettings: settings => call<void>(names.saveSettings, { settings }),
		shouldShowChangelog: () => call<boolean>(names.shouldShowChangelog),
		executeQuickAction: name => call<void>(names.executeQuickAction, { name }),

		openRepo: () => fire(names.openRepo),
		openFeedback: () => fire(names.openFeedback),

		browseSounds: () => call<string[]>(names.browseSounds),
		browseFolder: () => call<string | undefined>(names.browseFolder),
		getNameFromPath: path => call<string>(names.getNameFromPath, { path }),
		getDefaultMovePath: () => call<string>(names.getDefaultMovePath),
		parsePath: path => call<string | null>(names.parsePath, { path }),
		revealInExplorer: path => call<void>(names.revealInExplorer, { path }),

		startKeyRecordingSession: () => call<KeyRecordingSession>(names.startKeyRecordingSession),
		stopKeyRecordingSession: sessionId => fire(names.stopKeyRecordingSession, { sessionId }),
		setTextInputActive: active => fire(names.setTextInputActive, { active }),

		getNewsHtml: () => call<string>(names.getNewsHtml),
		getVersion: () => call<string>(names.getVersion),
		flushCompleted: request => fire(names.flushCompleted, { request }),

		play: uuid => fire(names.play, { uuid }),
		stop: uuid => fire(names.stop, { uuid }),
		stopAll: () => fire(names.stopAll),
		seek: (instanceId, positionMs) => fire(names.seek, { instanceId, positionMs }),

		updatesGetStatus: () => call<UpdateStatusDto>(names.updatesGetStatus),
		updatesCheckNow: () => call<UpdateStatusDto>(names.updatesCheckNow),
		// What the change leaves out the backend keeps: the keys the caller names are the ones
		// the command takes, and an absent one arrives as `None` on the Rust side.
		updatesSetSchedule: change => call<UpdateStatusDto>(names.updatesSetSchedule, { ...change }),
		updatesDismiss: version => call<UpdateStatusDto>(names.updatesDismiss, { version }),
	updatesInstallStart: () => call<UpdateInstallProgressDto>(names.updatesInstallStart),
	updatesInstallCancel: () => call<UpdateInstallProgressDto | null>(names.updatesInstallCancel),

	openRelease: url => call<void>(names.openRelease, { url }),

	getStorageInfo: () => call<StorageInfo>(names.getStorageInfo),
	openConfigFolder: () => call<void>(names.openConfigFolder),
	openSoundsFolder: () => call<void>(names.openSoundsFolder),
	prepareSoundsTransfer: path => call<SoundsTransferPrepareInfo>(names.prepareSoundsTransfer, { path }),
	transferSounds: (path, operationId) => call<SoundsTransferResult>(names.transferSounds, { path, operationId }),
};
}
