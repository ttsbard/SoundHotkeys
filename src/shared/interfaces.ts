import { IBaseData, IImportCleanupFailure, ISoundboardData, PlayData } from "./models/dataInterfaces";
import { uiSounds } from "./sharedUtils";

export type WindowState = "minimized" | "restored" | "maximized";
export type UpdaterState = "unknown" | "downloaded" | "downloading" | "upToDate";
export type Point = { x: number, y: number }
export type UISound = typeof uiSounds[number];

export type NonOptional<T> = {
	[P in keyof T]-?: Exclude<T[P], null>;
}

export type Optional<Type> = {
	[Property in keyof Type]+?: Type[Property];
};

export type CancelEventArgs = { cancel: boolean };

export interface IEquatable<T> {
	equals: (to: T) => boolean;
}

export interface JSONSerializable {
	toJSON: () => object;
}

export interface IDevice {
	id: string,
	volume: number
}

export interface PlayableAddedArgs {
	playable: IBaseData,
	isPlaying: boolean,
}

export interface PlayablesAddedArgs {
	playables: PlayableAddedArgs[],
	parentUuid: string,
	index?: number,
	/** Set only when the playables were just created (never when moved): a new group is shown expanded immediately. */
	initialExpanded?: boolean,
}

export interface SoundboardAddedArgs {
	soundboard: ISoundboardData,
	index?: number,
	isCurrent: boolean,
}

/** Names-only snapshot of a playable and of everything nested inside it (a sound has no
 * children). Lets the renderer search inside groups that were never loaded for display. */
export interface INameNode {
	uuid: string,
	name: string,
	isGroup: boolean,
	children: INameNode[],
}

export interface ContainerSortedArgs {
	containerUuid: string,
	itemsUuids: string[],
}

/** A report of a key recording session (`keyRecordingProgress`): what is down while the
 * session runs, and the one report that ends it. A session has exactly one final report,
 * `completed` or `cancelled`, and reports nothing after it. */
export interface KeyRecordingArgs {
	uuid: string,
	/** The keys of the recording: what is down while the session runs and what the first
	 * release latched once every key came back up (`completed`); empty for a session that was
	 * given up (`cancelled`). */
	combination: number[],
	/** Whether this is the final report of a session that recorded its keys: the backend ends a
	 * session by itself once every key of the recording has come back up. */
	completed: boolean,
	/** Whether this is the final report of a session that was given up instead, keeping
	 * nothing: an Escape went down under it, or it was stopped — by its recorder, by a window
	 * that lost the focus, or by a session that started over it. */
	cancelled: boolean,
}

/** A key recording session as the backend started it: what `startKeyRecordingSession`
 * answers. */
export interface KeyRecordingSession {
	/** The id of the session: what its `keyRecordingProgress` events carry, and what ends it. */
	sessionId: string,
	/** Whether the keyboard hook reports the keys of the session and ends it. Without a hook
	 * no key is reported: the window reads them off its own keyboard events, ends the session
	 * itself, and closes it by its id, which the backend then reports as given up. */
	hookAvailable: boolean,
}

/** What a key recorder raised a recording of its own with: the combination the field took in,
 * and what it held when the recording began. The form around it can give the old combination
 * back when the new one is given up (a conflict answered with "Cancel"). */
export interface KeysRecordedArgs {
	keys: number[],
	previousKeys: number[],
}

export interface IPlayableArgs {
	data: IBaseData,
	isPlaying: boolean,
	isInLinkedSoundboard: boolean,
}

export interface IPlayArgs {
	data: PlayData,
	softError: boolean,
}

export type IAddSoundsResult =
	| {
		status: "saved", containerUuid: string,
		/** The sounds of the import whose original files were kept; absent when every original
		 * was removed. */
		cleanupFailures?: IImportCleanupFailure[],
	}
	| { status: "moveFailed" }
	| { status: "saveFailed", containerUuid: string, error: string };
