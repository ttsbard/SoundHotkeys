import { ExposedEvent } from "./events";
import {
	ContainerSortedArgs,
	IPlayArgs,
	KeyRecordingArgs,
	NonOptional,
	PlayablesAddedArgs,
	SoundboardAddedArgs,
	WindowState
} from "./interfaces";
import { IBaseData, IGroupProgressView, ISettingsData, ISoundboardData, PlaybackEvent, SoundsTransferProgressDto, UuidHierarchyData } from "./models/dataInterfaces";
import type { UpdateInstallProgressDto, UpdateStatusDto } from "./updates";

/** The events the backend sends to the UI. Every member is an event name of `AppEvent` in
 * `crates/ms-core/src/ports.rs`, spelled the same, and carries the same payload. */
class ConcreteEvents {
	keybindsStateChanged: ExposedEvent<boolean> | null = null;
	overlapSoundsStateChanged: ExposedEvent<boolean> | null = null;
	loopSoundsChanged: ExposedEvent<boolean> | null = null;
	settingsChanged: ExposedEvent<ISettingsData> | null = null;
	playablesAdded: ExposedEvent<PlayablesAddedArgs> | null = null;
	playableChanged: ExposedEvent<IBaseData> | null = null;
	playableRemoved: ExposedEvent<IBaseData> | null = null;
	/** Reasons, one per file, why the sounds of an import could not be added. */
	soundsAddFailed: ExposedEvent<string[]> | null = null;
	groupProgressChanged: ExposedEvent<IGroupProgressView> | null = null;
	soundboardAdded: ExposedEvent<SoundboardAddedArgs> | null = null;
	soundboardChanged: ExposedEvent<ISoundboardData> | null = null;
	soundboardRemoved: ExposedEvent<ISoundboardData> | null = null;
	containerSorted: ExposedEvent<ContainerSortedArgs> | null = null;
	windowStateChanged: ExposedEvent<WindowState> | null = null;
	windowFocusChanged: ExposedEvent<boolean> | null = null;
	keyRecordingProgress: ExposedEvent<KeyRecordingArgs> | null = null;
	currentSoundboardChanged: ExposedEvent<ISoundboardData> | null = null;
	zoomFactorChanged: ExposedEvent<number> | null = null;
	/** The window is about to go away, to the tray or with the application: what it still
	 * holds that is not saved is to be saved now, and `flushCompleted` said when it is, with
	 * the number this carries. */
	flushRequested: ExposedEvent<number> | null = null;

	// The update checks and the in-app installation. Both are emitted straight from the
	// Tauri handle, not through the channel of the core.
	/** The whole update state, after every completed check and probe. */
	updateStatusChanged: ExposedEvent<UpdateStatusDto> | null = null;
	/** The progress of the installation: its stage, and where the download is. */
	updateInstallProgress: ExposedEvent<UpdateInstallProgressDto> | null = null;

	// The transfer of the sounds to another folder (`docs/roadmaps/10-folders.md`). Emitted
	// straight from the Tauri handle, not through the channel of the core.
	/** The progress of a transfer: its phase, and where the copying is. The attempts are told
	 * apart by their operation id. */
	soundsTransferProgress: ExposedEvent<SoundsTransferProgressDto> | null = null;

	// Audio
	/** The copies of a launch, with their instance ids. The audio is played by the backend:
	 * the UI only tracks the copies, to highlight what plays and to feed the seekbar. */
	play: ExposedEvent<IPlayArgs> | null = null;
	/** The last instance of a playable stopped playing. */
	stop: ExposedEvent<string> | null = null;
	playing: ExposedEvent<UuidHierarchyData> | null = null;
	notPlaying: ExposedEvent<UuidHierarchyData> | null = null;
	/** Why a launch was refused (the free-text reason of the backend, or a code of the error registry). */
	playError: ExposedEvent<string> | null = null;
	/** A report of the audio engine about one launched copy: when it starts, ends or fails,
	 * and where it is (for the seekbar). */
	playbackEvent: ExposedEvent<PlaybackEvent> | null = null;
}

// eslint-disable-next-line @typescript-eslint/no-unused-vars
type ExtractExposedEventType<T> = T extends ExposedEvent<infer T> ? T : never;
type MapEventType<T> = { [P in keyof T]: ExtractExposedEventType<T[P]> }

export type Events = NonOptional<ConcreteEvents>
export type EventsMap = MapEventType<Events>;
export const eventsKeys = Object.keys(new ConcreteEvents()) as (keyof Events)[];
