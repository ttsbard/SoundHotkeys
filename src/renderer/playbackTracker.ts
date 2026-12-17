/**
 * What the window knows about the copies that play.
 *
 * The fork had an `AudioPlayer` here: the renderer decoded and played every sound itself, and
 * reported each copy back to the main process. The audio now lives in the backend (`ms-audio`),
 * so nothing is played in the window anymore. It only follows what the backend says: the
 * `play` event names the copies of a launch, the `playbackEvent` events say where each one is
 * and when it is over, and the seekbar asks `seek` to move one.
 */

import { t } from "../i18n";
import { presentPlayError } from "../ipc/commandError";
import { Event, ExposedEvent } from "../shared/events";
import type { IPlayArgs } from "../shared/interfaces";
import type { PlaybackEvent, PlayingInstance } from "../shared/models/dataInterfaces";
import { MessageModal } from "./modals";
import { playUiSound } from "./uiSounds";

/** One launched copy of a sound as the window sees it: no audio output, only where the copy
 * is, for the seekbar. */
export class PlaybackInstance {
	public started = false;
	public positionMs = 0;
	public durationMs = 0;

	constructor(
		public readonly playableUuid: string,
		/** Identifies this copy among the instances of the same sound. */
		public readonly instanceId: string,
	) { }

	/** Where the copy is, in seconds. */
	public get currentTime(): number { return this.positionMs / 1000; }
	/** How long the sound is, in seconds; 0 until the backend reported it. */
	public get duration(): number { return this.durationMs / 1000; }

	/** Moves the copy to a position in milliseconds. The backend reports where it goes on from there. */
	public seek(positionMs: number): void {
		window.actions.seek(this.instanceId, Math.round(positionMs));
	}

	private readonly _onTimeUpdate = new Event<PlaybackInstance>();
	/** Raised with every position the backend reports. */
	public get onTimeUpdate(): ExposedEvent<PlaybackInstance> { return this._onTimeUpdate.expose(); }

	/** Takes what a progress report says. */
	report(positionMs: number, durationMs: number): void {
		this.positionMs = positionMs;
		this.durationMs = durationMs;
		this._onTimeUpdate.raise(this);
	}
}

/** What the launch of a copy was, which decides whether its failure is shown. */
interface Launch {
	/** A hotkey press: a failure is only heard, not shown. */
	softError: boolean;
	/** The launch was one sound on its own, as a click on a sound is. */
	single: boolean;
}

export default class PlaybackTracker {
	private readonly instances = new Map<string, PlaybackInstance>();
	private readonly launches = new Map<string, Launch>();
	private currentSingle: PlaybackInstance | null = null;

	private readonly _seekbarUpdate = new Event<PlaybackInstance | null>();
	/** The one copy that plays alone, for the seekbar; null when none or several play. Raised
	 * when that copy changes. */
	public get seekbarUpdate(): ExposedEvent<PlaybackInstance | null> { return this._seekbarUpdate.expose(); }

	constructor() {
		window.events.play.addHandler(this.handlePlay);
		window.events.stop.addHandler(this.handleStop);
		window.events.playError.addHandler(this.handlePlayError);
		window.events.playbackEvent.addHandler(this.handlePlaybackEvent);
	}

	/** Takes over the copies that were started while no window existed, as the initial content
	 * names them. Their positions arrive with the next reports. */
	public restore(instances: readonly PlayingInstance[]): void {
		for (const { uuid, instanceId } of instances) this.add(uuid, instanceId, { softError: true, single: false });
		this.updateSeekbar();
	}

	/** The copies the window follows right now. */
	public get following(): readonly PlaybackInstance[] {
		return [...this.instances.values()];
	}

	private add(uuid: string, instanceId: string, launch: Launch): PlaybackInstance {
		const instance = new PlaybackInstance(uuid, instanceId);
		this.instances.set(instanceId, instance);
		this.launches.set(instanceId, launch);
		return instance;
	}

	private remove(instance: PlaybackInstance): boolean {
		this.launches.delete(instance.instanceId);
		return this.instances.delete(instance.instanceId);
	}

	/** Updates the seekbar state only if needed. */
	private updateSeekbar(): void {
		const previous = this.currentSingle;
		const playing = [...this.instances.values()];
		this.currentSingle = playing.length === 1 ? playing[0]! : null;
		if (previous !== this.currentSingle) this._seekbarUpdate.raise(this.currentSingle);
	}

	private reportFailure(): void {
		void playUiSound("error");
	}

	handlePlay = ({ data, softError }: IPlayArgs): void => {
		const single = data.sounds.length === 1;
		for (const sound of data.sounds) this.add(sound.uuid, sound.instanceId, { softError, single });
		this.updateSeekbar();
	};

	handleStop = (uuid: string): void => {
		// The backend sends this once the last copy of a playable is gone: the copies
		// normally left on their own reports before. It matters for the reports that were
		// missed, by a window that did not exist yet.
		let removed = false;
		for (const instance of [...this.instances.values()]) {
			if (instance.playableUuid === uuid) removed = this.remove(instance) || removed;
		}
		if (removed) this.updateSeekbar();
	};

	handlePlayError = (reason: string): void => {
		this.reportFailure();
		void new MessageModal(t("errors.play.title"), presentPlayError(reason), true).open();
	};

	handlePlaybackEvent = (event: PlaybackEvent): void => {
		if ("progress" in event) {
			this.instances.get(event.progress.instanceId)?.report(event.progress.positionMs, event.progress.durationMs);
		} else if ("started" in event) {
			const instance = this.instances.get(event.started.instanceId);
			if (instance) instance.started = true;
		} else if ("ended" in event) {
			const instance = this.instances.get(event.ended.instanceId);
			if (instance && this.remove(instance)) this.updateSeekbar();
		} else if ("failed" in event) {
			const { instanceId, reason } = event.failed;
			const launch = this.launches.get(instanceId);
			const instance = this.instances.get(instanceId);
			if (instance) this.remove(instance);
			this.updateSeekbar();
			this.reportFailure();
			// A hotkey press fails quietly, the sound being the hint; a click on a sound of
			// its own says what went wrong.
			if (launch && !launch.softError && launch.single) {
				void new MessageModal(t("errors.play.title"), reason, true).open();
			}
		}
	};
}
