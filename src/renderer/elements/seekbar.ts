/**
 * The strip at the bottom of the panel that follows the one copy that plays alone: where it
 * is, and a slider to move it.
 *
 * Nothing is played here. The window follows the copy through `PlaybackTracker` (the `play`
 * and `playbackEvent` events of the backend), and the slider asks the backend to `seek`. The
 * audio engine has no pause, so the button of the strip stops the copy instead.
 */

import { bindLanguage, t } from "../../i18n";
import type { PlaybackInstance } from "../playbackTracker";
import MSR from "../msr";
import Utils from "../util/utils";
import { IconButton, Slider } from "../elements";

export default class Seekbar extends HTMLElement {
	private didConnect = false;
	private isScrubbing = false;
	private sliderElement: Slider;
	private buttonElement: IconButton;
	private timeElement: HTMLSpanElement;
	private detachLanguage: (() => void) | null = null;

	private _currentInstance: PlaybackInstance | null = null;
	get currentInstance(): PlaybackInstance | null {
		return this._currentInstance;
	}
	set currentInstance(value: PlaybackInstance | null) {
		if (this._currentInstance) {
			this._currentInstance.onTimeUpdate.removeHandler(this.handleUpdate);
		}
		this.isScrubbing = false;
		this._currentInstance = value;
		if (value) value.onTimeUpdate.addHandler(this.handleUpdate);
		this.setVisibility(value != null);
		this.updateTime();
	}

	constructor() {
		super();
		this.sliderElement = new Slider(undefined, 1);
		this.buttonElement = new IconButton();
		this.timeElement = document.createElement("span");
	}

	protected connectedCallback(): void {
		if (this.didConnect) return;

		this.buttonElement.setAttribute("icon", "stop");
		this.buttonElement.addEventListener("click", this.handleStopClick);

		this.timeElement.textContent = "00:00";

		// Any position of the slider addresses a moment of the sound.
		this.sliderElement.step = null;
		this.sliderElement.setAttribute("aria-label", t("seekbar.position"));
		this.sliderElement.addEventListener("change", this.handleChange);
		this.sliderElement.addEventListener("input", this.handleInput);

		this.append(this.buttonElement, this.timeElement, this.sliderElement);
		this.style.display = "none";
		this.didConnect = true;

		// The command of the button is a message: it follows the language.
		this.detachLanguage = bindLanguage(() => {
			this.buttonElement.setAttribute("aria-label", t("common.stop"));
			this.sliderElement.setAttribute("aria-label", t("seekbar.position"));
		});
		MSR.instance.playback.seekbarUpdate.addHandler(this.handlePlayingInstanceChanged);
	}

	protected disconnectedCallback(): void {
		MSR.instance.playback.seekbarUpdate.removeHandler(this.handlePlayingInstanceChanged);
		this.detachLanguage?.();
		this.detachLanguage = null;
	}

	private setVisibility(value: boolean): void {
		if (value) {
			this.style.display = "";
			void this.offsetWidth; // Trigger reflow
			this.classList.add("visible");
		} else {
			this.classList.remove("visible");
			setTimeout(() => {
				if (!this.currentInstance) this.style.display = "none";
			}, 200);
		}
	}

	private updateTime(): void {
		const instance = this.currentInstance;
		if (!instance) return;
		// While the slider is held, it says where the copy is asked to go, not where it is.
		if (!this.isScrubbing) this.sliderElement.value = this.scrubValueOf(instance.currentTime, instance.duration);
		this.timeElement.textContent = Utils.getTimeString(this.isScrubbing
			? this.sliderElement.value * instance.duration
			: instance.currentTime);
	}

	/** The position of the slider (0 to 1) for a moment of the sound. Until the backend said
	 * how long the sound is, the copy is at the start. */
	private scrubValueOf(currentTime: number, duration: number): number {
		return duration > 0 ? Math.min(1, Math.max(0, currentTime / duration)) : 0;
	}

	// Handlers

	private handlePlayingInstanceChanged = (instance: PlaybackInstance | null): void => {
		this.currentInstance = instance;
	};

	private handleStopClick = (): void => {
		if (this.currentInstance) window.actions.stop(this.currentInstance.playableUuid);
	};

	private handleInput = (): void => {
		const instance = this.currentInstance;
		if (!instance) return;
		if (!this.isScrubbing) this.isScrubbing = true;
		this.updateTime();
		// The slider is live: the copy follows it while it is dragged.
		instance.seek(this.sliderElement.value * instance.durationMs);
	};

	private handleChange = (): void => {
		const instance = this.currentInstance;
		if (!instance) return;
		// What the slider did not report while it was held: the last position is asked for
		// once more, and the clock of the copy is trusted again from here.
		this.isScrubbing = false;
		instance.seek(this.sliderElement.value * instance.durationMs);
	};

	private handleUpdate = (): void => {
		this.updateTime();
	};
}
