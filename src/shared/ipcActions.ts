import { IAddSoundsResult, INameNode, IPlayableArgs, KeyRecordingSession, NonOptional, UpdaterState } from "./interfaces";
import { GroupMode, AudioDeviceInfo, IBaseData, IGroupData, ISettingsData, ISoundData, ISoundboardData, IUnfinishedImport, OptionalSettings, SoundsTransferPrepareInfo, SoundsTransferResult, StorageInfo } from "./models/dataInterfaces";
import { ActionName } from "./quickActions";
import type { UpdateInstallProgressDto, UpdateSettings, UpdateStatusDto } from "./updates";

/** The requests the UI sends to the application. Every member is implemented by the transport
 * (`src/transport.ts`): as a Tauri command in `TauriTransport`, in memory in `MockTransport`. */
class ConcreteActions {
	minimize: (() => void) | null = null;
	toggleMaximizedState: (() => void) | null = null;
	close: (() => void) | null = null;
	/** Starts the native move of the window: the titlebar drags by it, and the double click
	 * of the titlebar never reaches it, for the window is not maximized from there. */
	startWindowDrag: (() => void) | null = null;

	zoomIncrement: ((value: number) => void) | null = null;
	zoomSet: ((val: number) => void) | null = null;
	zoomGet: (() => Promise<number>) | null = null;
	zoomReset: (() => void) | null = null;

	/** `operationId` names one import attempt: a request that arrives twice with it imports nothing twice, and gets the first one's result. */
	addSounds: ((sounds: ISoundData[], destinationId: string | null, moveFile: boolean, startIndex?: number, operationId?: string) => Promise<IAddSoundsResult>) | null = null;
	saveSoundboards: (() => Promise<void>) | null = null;
	getUnfinishedImports: (() => Promise<IUnfinishedImport[]>) | null = null;
	cancelUnfinishedImport: ((operationId: string) => Promise<void>) | null = null;
	editPlayable: ((data: IBaseData) => Promise<void>) | null = null;
	copyOrMovePlayable: ((uuid: string, destinationId: string | null, move: boolean, destinationIndex: number) => Promise<void>) | null = null;
	deletePlayable: ((uuid: string) => Promise<void>) | null = null;
	getSoundDataFromPaths: ((paths: string[]) => Promise<ISoundData[]>) | null = null;
	getValidSoundPaths: ((paths: string[]) => Promise<string[]>) | null = null;
	getPlayableRoot: ((uuid: string) => Promise<ISoundboardData | undefined>) | null = null;
	getPlayable: ((uuid: string) => Promise<IPlayableArgs | undefined>) | null = null;
	getContainerItems: ((uuid: string) => Promise<IPlayableArgs[]>) | null = null;
	getContainerNames: ((uuid: string) => Promise<INameNode[]>) | null = null;
	createGroup: ((mainUuid: string, secondUuid: string, copy: boolean) => Promise<void>) | null = null;
	ungroupGroup: ((groupUuid: string) => Promise<void>) | null = null;
	createEmptyGroup: ((soundboardUuid: string, name: string, mode?: GroupMode) => Promise<IGroupData>) | null = null;
	resetGroupProgress: ((groupUuid: string) => Promise<void>) | null = null;

	getSoundboard: ((uuid: string) => Promise<{ soundboard: ISoundboardData, isAlone: boolean }>) | null = null;
	getNewSoundboard: (() => Promise<ISoundboardData>) | null = null;
	addSoundboard: ((soundboard: ISoundboardData) => Promise<void>) | null = null;
	moveSoundboard: ((uuid: string, destinationIndex: number) => Promise<void>) | null = null;
	deleteSoundboard: ((uuid: string) => Promise<void>) | null = null;
	editSoundboard: ((soundboard: ISoundboardData) => Promise<void>) | null = null;
	setCurrentSoundboard: ((uuid: string) => void) | null = null;
	getCurrentSoundboard: (() => Promise<ISoundboardData | undefined>) | null = null;
	getSoundboards: (() => Promise<ISoundboardData[]>) | null = null;
	getInitialSoundboardIndex: (() => Promise<number>) | null = null;
	sortSoundboard: ((uuid: string) => Promise<void>) | null = null;

	flagChangelogViewed: (() => void) | null = null;
	installUpdate: (() => void) | null = null;
	quitApp: (() => void) | null = null;
	checkUpdate: (() => Promise<UpdaterState>) | null = null;

	setMainDevice: ((uuid?: string, volume?: number) => void) | null = null;
	setSecondaryDevice: ((uuid?: string, volume?: number) => void) | null = null;
	/** The output devices the user can pick from. */
	getAudioDevices: (() => Promise<AudioDeviceInfo[]>) | null = null;
	/** Changes the volume of a device while its sounds play, without saving anything: the live
	 * preview of the volume sliders. */
	setDeviceVolumeLive: ((device: "main" | "secondary", volume: number) => void) | null = null;

	getSettings: (() => Promise<ISettingsData>) | null = null;
	/** Resolves once the settings are written; the backend then sends `settingsChanged`. A
	 * rejection means nothing was saved. */
	saveSettings: ((settings: OptionalSettings) => Promise<void>) | null = null;
	shouldShowChangelog: (() => Promise<boolean>) | null = null;
	executeQuickAction: ((name: ActionName) => Promise<void>) | null = null;

	openRepo: (() => void) | null = null;
	openFeedback: (() => void) | null = null;
	/** Opens the page of a release the update checks found, in the browser: only the release
	 * pages of this repository are taken. */
	openRelease: ((url: string) => Promise<void>) | null = null;

	browseSounds: (() => Promise<string[]>) | null = null;
	browseFolder: (() => Promise<string | undefined>) | null = null;
	getNameFromPath: ((path: string) => Promise<string>) | null = null;
	getDefaultMovePath: (() => Promise<string>) | null = null;
	parsePath: ((path: string) => Promise<string | null>) | null = null;
	/** Opens a sound file in the file manager of the platform, with the file itself selected. */
	revealInExplorer: ((path: string) => Promise<void>) | null = null;

	/** Starts a key recording session: its id, and whether the keyboard hook reports the keys
	 * of it (`KeyRecordingSession`). */
	startKeyRecordingSession: (() => Promise<KeyRecordingSession>) | null = null;
	/** Ends a key recording session, which the backend reports as given up (`cancelled`). */
	stopKeyRecordingSession: ((uuid: string) => void) | null = null;
	/** Says whether a text field of the window has the focus, so the keys the user types set no hotkey off. */
	setTextInputActive: ((active: boolean) => void) | ((active: boolean) => Promise<void>) | null = null;

	getNewsHtml: (() => Promise<string>) | null = null;
	getVersion: (() => Promise<string>) | null = null;
	/** Says the window handed over what it still held that was not saved, as `flushRequested`
	 * asked under this number: it may go away now. */
	flushCompleted: ((request: number) => void) | null = null;

	// Audio
	/** Starts a playable; the copies it launches come back as `play` events. */
	play: ((uuid: string) => void) | null = null;
	/** Stops every copy of a playable. */
	stop: ((uuid: string) => void) | null = null;
	stopAll: (() => void) | null = null;
	/** Moves one launched copy, addressed by the instanceId it was started with, to a position. */
	seek: ((instanceId: string, positionMs: number) => void) | null = null;

	// The update checks and the in-app installation (`docs/roadmaps/09-updates.md`).
	/** The whole update state, without starting a check: what the bubble, the About dialog and
	 * the settings section start from. */
	updatesGetStatus: (() => Promise<UpdateStatusDto>) | null = null;
	/** A manual check now: the attempt (time and outcome) is recorded and broadcast. */
	updatesCheckNow: (() => Promise<UpdateStatusDto>) | null = null;
	/** Changes the schedule of the checks: what the change names; what it leaves out stays.
	 * The interval is clamped to 1..=7 days by the backend. */
	updatesSetSchedule: ((change: Partial<UpdateSettings>) => Promise<UpdateStatusDto>) | null = null;
	/** Hides the update bubble for one release version, across checks and restarts. */
	updatesDismiss: ((version: string) => Promise<UpdateStatusDto>) | null = null;
	/** Starts the install pipeline: check, download, verify, launch. The pipeline runs
	 * detached; its progress arrives as `updateInstallProgress` events. */
	updatesInstallStart: (() => Promise<UpdateInstallProgressDto>) | null = null;
	/** Cancels the running installation while it is still downloading: `null` when nothing
	 * cancellable is running anymore. */
	updatesInstallCancel: (() => Promise<UpdateInstallProgressDto | null>) | null = null;

	// The folders, and the transfer of the sounds between them
	// (`docs/roadmaps/10-folders.md`).
	/** Where the profile is, and where the sounds are in it: what the folders section of the
	 * settings starts from. */
	getStorageInfo: (() => Promise<StorageInfo>) | null = null;
	/** Opens the folder of the profile in the file manager of the platform. */
	openConfigFolder: (() => Promise<void>) | null = null;
	/** Opens the folder the sounds are in now, in the file manager of the platform. */
	openSoundsFolder: (() => Promise<void>) | null = null;
	/** Scans the sounds and checks the target: what a transfer to the folder would move, where
	 * to, and how much of it. `null` is the reset to the standard folder. Nothing is moved
	 * yet, and nothing stops another preparation meanwhile. */
	prepareSoundsTransfer: ((path: string | null) => Promise<SoundsTransferPrepareInfo>) | null = null;
	/** Moves the sounds to the folder, or back to the standard one with `null`. The progress
	 * arrives as `soundsTransferProgress` events under the operation id; the answer comes
	 * once the copy is whole, the profile is saved, and the old folder is cleaned out. */
	transferSounds: ((path: string | null, operationId: string) => Promise<SoundsTransferResult>) | null = null;
}

export type Actions = NonOptional<ConcreteActions>;
export const actionsKeys = Object.keys(new ConcreteActions()) as (keyof Actions)[];
