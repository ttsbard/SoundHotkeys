import { IDevice, IPlayableArgs, Optional } from "../interfaces";
import { ActionName } from "../quickActions";
import type { UpdateSettings } from "../updates";

export interface IBaseData {
	uuid: string;
	name: string;
	volume: number;
	keys: number[];
	isGroup: boolean;
}

export interface ISoundData extends IBaseData {
	path: string;
}

export type GroupMode = "sequence" | "random" | "first" | "combine" | "shuffle";
export type GroupBusyPolicy = "app" | "skipWhenPlaying";
export interface IGroupData extends IBaseData {
	mode: GroupMode;
	busyPolicy: GroupBusyPolicy;
	progress?: IGroupProgressView;
}

/** UI-facing snapshot of the playback progress of a single group. */
export interface IGroupProgressView {
	groupUuid: string;
	/** Shuffle: number of entries already played in the current cycle. Sequence: 1-based position
	 * of the last played child, or 0 when it has not played yet / was reset. Other modes: 0. */
	playedCount: number;
	/** Current number of direct children of the group. */
	totalCount: number;
	/** Shuffle: uuids of the played entries of the current cycle. Other modes: []. */
	playedChildUuids: string[];
}

export interface ISoundboardData extends IBaseData {
	linkedFolder: string | null;
	hasSounds: boolean;
}

/** The last uuid belongs to the deepest item. The first belongs to the root. */
export type UuidHierarchyData = string[];

/** One launched copy of a sound. */
export type Audio = {
	uuid: string,
	/** Identifies this copy among the instances of the same sound. It is what the audio engine
	 * reports back about the copy, and what a seek addresses. */
	instanceId: string,
	path: string,
	volume: number
}

export type PlayData = {
	sounds: Audio[],
	devices: readonly IDevice[],
	loops: boolean,
}

/** An output device as the audio engine lists it (`AudioDeviceInfo` of `ms-core`). `"default"`
 * is whatever device the system plays on; every other id is the device's name. */
export interface AudioDeviceInfo {
	id: string,
	name: string,
	isDefault: boolean,
}

/** A copy that plays when the window loads: the initial content reports the copies that go on
 * playing in the background, so the seekbar can re-attach after the WebView was recreated. */
export interface PlayingInstance {
	uuid: string,
	instanceId: string,
}

/** A report of the audio engine about one launched copy (`PlaybackEvent` of `ms-core`): the
 * payload of the `playbackEvent` event. Serialized, a report is `{ "<kind>": { instanceId, ... } }`. */
export type PlaybackEvent =
	| { started: { instanceId: string } }
	| { ended: { instanceId: string } }
	| { failed: { instanceId: string, reason: string } }
	| { progress: { instanceId: string, positionMs: number, durationMs: number } };

/** The languages of the interface. The code is what the settings save and what names the
 * catalogs in `locales/`. */
export const locales = ["en", "ru"] as const;
export type Locale = (typeof locales)[number];

/** What the × of the title bar does. */
export type CloseAction = "tray" | "exit";

/** The colors of the interface. The attribute of the root element is what `vars.css` goes by
 * (`src/renderer/util/theme.ts`); a profile saved without it is dark. */
export const themes = ["dark", "light"] as const;
export type Theme = (typeof themes)[number];

export interface ISettingsData {
	/** What the × of the title bar does: `"exit"` ends the application; `"tray"` leaves it in
	 * its tray with the window gone, and the tray icon brings the window back. `Alt+F4` and
	 * the close of the system always end the application, whatever this says. */
	closeAction: CloseAction,
	/** Whether a minimized window stays on the taskbar: what the `−` button does. Without it
	 * the window goes to the tray instead, and only the tray is left of it. */
	minimizeToTaskbar: boolean,
	/** Whether SoundHotkeys starts when the user signs into Windows. It is an entry of the
	 * registry of the current user; the backend writes it as this is saved, and a registry
	 * that refuses is an error of the save. */
	startOnWindowsLogin: boolean,
	/** Whether such a start begins with the window hidden, the tray alone. It acts only with
	 * `startOnWindowsLogin`; a start by hand always shows the window. */
	startMinimizedToTray: boolean,
	mainDevice: string,
	secondaryDevice: string,
	mainDeviceVolume: number,
	secondaryDeviceVolume: number,
	selectedSoundboard: number,
	/** The uuid of the soundboard `selectedSoundboard` is the index of; absent in an old
	 * profile or after it was removed. */
	selectedSoundboardUuid?: string | null,
	latestLogViewed: number,
	showSoundDragTutorial: boolean,
	soundsLocation: string,
	pttKeys: number[],
	processKeysOnRelease: boolean,
	windowSize: number[],
	windowPosition: number[],
	windowIsMaximized: boolean,
	/** The hotkey of every quick action that has one. A JSON object on the wire (Tauri does not
	 * carry `Map`s), so an action without an entry simply has none. */
	quickActionKeys: Partial<Record<ActionName, number[]>>,
	/** Whether each quick action is on; an action without an entry has the default of a new profile. */
	quickActionStates: Partial<Record<ActionName, boolean>>,
	/** The language of the interface. A profile saved without it is English. */
	locale: Locale,
	/** The colors of the interface: dark by default, or light. Applied at startup, on the
	 * window that comes back from the tray, and on every save. */
	theme: Theme,
	/** The zoom of the main window, the factor of its webview, between 0.2 and 2. Left out
	 * while it is 1, and absent in a profile of an older version: the window is then made at
	 * 100%. Saved like any other setting, so that the window is made again with it — from the
	 * tray, or after a start. */
	zoomFactor?: number,
	/** The schedule of the update checks (`docs/roadmaps/09-updates.md`). A profile saved
	 * without it has the defaults: one check at startup, none periodic, a one-day interval.
	 * The section is sent whole on every save of it. */
	updates: UpdateSettings,
}

export type OptionalSettings = Optional<ISettingsData>;

/** Where the profile lives, and where the sounds are in it (`StorageInfo` of the backend).
 * The folder of the configuration holds `settings.json`, `soundboards.json` and the logs. */
export interface StorageInfo {
	configDir: string,
	soundsDir: string,
	/** Whether the sounds are in the standard folder, where imports go without a setting:
	 * what the reset of the folders section is about. */
	isDefaultSoundsDir: boolean,
}

/** What preparing a transfer of the sounds found: what moves, where to, and how much of it. */
export interface SoundsTransferPrepareInfo {
	sourcePath: string,
	targetPath: string,
	totalBytes: number,
}

/** The phases of a transfer of the sounds, as the progress event names them. */
export type SoundsTransferPhase = "preparing" | "copying" | "finalizing";

/** The progress of a running transfer of the sounds (`soundsTransferProgress`). The window
 * listens for the events of its own attempt alone, by the operation id it named it with. */
export interface SoundsTransferProgressDto {
	operationId: string,
	phase: SoundsTransferPhase,
	completedBytes: number,
	totalBytes: number,
}

/** What a completed transfer of the sounds left the folders as. */
export interface SoundsTransferResult {
	path: string,
	isDefault: boolean,
}

/** A sound that was added, but whose original file could not be removed afterwards: the sound
 * plays from its imported file, and the original is still where it was. */
export interface IImportCleanupFailure {
	soundUuid: string,
	sourcePath: string,
	destinationPath: string,
	reason: string,
}

/** An unfinished import found in `ImportOperations.json` at startup, with its original
 * `operationId` and parameters so the UI can let the user resume or cancel it. */
export interface IUnfinishedImport {
	operationId: string,
	playables: ISoundData[],
	destinationId: string | null,
	moveFile: boolean,
	startIndex?: number | null,
	staged: boolean,
}

/** Everything the window needs when it loads. The WebView is unloaded while the app sits in
 * the tray, so a (re)created window has no state of its own: it hydrates from this snapshot. */
export interface IInitialContent {
	readonly settings: ISettingsData,
	readonly soundboards: ISoundboardData[],
	readonly initialPlayables: IPlayableArgs[],
	readonly shouldShowChangelog: boolean,
	/** The output devices the user can pick from. */
	readonly audioDevices: readonly AudioDeviceInfo[],
	/** The copies that play at the time of the snapshot, the ones started by a hotkey while no
	 * window existed included. */
	readonly playingInstances: readonly PlayingInstance[],
	/** The soundboard `initialPlayables` are of, taken in the same snapshot; null without one. */
	readonly currentSoundboardUuid?: string | null,
	/** Unfinished imports detected at startup. */
	readonly unfinishedImports?: readonly IUnfinishedImport[],
}
