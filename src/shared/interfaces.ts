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

export interface KeyRecordingArgs {
	uuid: string,
	combination: number[],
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
