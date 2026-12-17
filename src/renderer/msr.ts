/** MegaSoundboardRenderer - Represents an instance of the main renderer process. */
import DraggableManager from "./draggableManager";
import ModalManager from "./modalManager";
import PlaybackTracker from "./playbackTracker";

export default class MSR {
	private static _instance: MSR | null = null;
	public static get instance(): MSR { return (MSR._instance ??= new MSR()); }

	readonly modalManager: ModalManager;
	/** Follows the copies the backend plays (there is no audio player in the window anymore). */
	readonly playback: PlaybackTracker;
	readonly draggableManager: DraggableManager;

	private constructor() {
		this.modalManager = new ModalManager();
		this.playback = new PlaybackTracker();
		this.draggableManager = new DraggableManager();
	}
}
