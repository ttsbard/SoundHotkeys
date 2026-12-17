import Keys from "../../shared/keys";
import { Event, ExposedEvent } from "../../shared/events";
import { KeyRecordingArgs } from "../../shared/interfaces";
import { bindLanguage, t } from "../../i18n";
import { describeCommandError, presentCommandError } from "../../ipc/commandError";

export default class KeyRecorder extends HTMLElement {
	/** The recorder that last asked for a session: the backend records for one at a time. */
	private static activeRecorder: KeyRecorder | null = null;
	public static get hasActiveRecorder(): boolean { return KeyRecorder.activeRecorder != null; }

	private labelElement!: HTMLSpanElement;
	private indicatorElement!: HTMLSpanElement;

	private currentRecordingSessionId: string | null = null;
	private recordingBuffer: number[] = [];
	/** Asked for a session, which the backend has not answered yet. */
	private isPending = false;
	/** Bumped whenever a start is dropped: an answer that comes after is for a session to close. */
	private startGeneration = 0;
	/** Progress of sessions the backend has not named to this recorder yet, by session. */
	private readonly pendingProgress = new Map<string, number[]>();

	private _onClear = new Event<void>;
	get onClear(): ExposedEvent<void> { return this._onClear.expose(); }

	private _keys: number[] = [];
	get keys(): number[] {
		return this._keys;
	}
	set keys(keys: number[]) {
		this._keys = keys;
		if (this.isConnected) this.setDisplayedKeys(Keys.toKeyStringArray(keys));
	}

	get isRecording(): boolean { return this.currentRecordingSessionId != null || this.isPending; }

	protected connectedCallback(): void {
		const label = document.createElement("span");
		label.classList.add("keyrecorder-label");
		this.labelElement = label;

		const indicator = document.createElement("span");
		indicator.classList.add("keyrecorder-indicator");
		this.indicatorElement = indicator;

		this.append(label, indicator);

		this.updateTexts();
		this.detachLanguage = bindLanguage(this.updateTexts);

		this.addEventListener("click", () => {
			if (this.isRecording) this.stop();
			else void this.start();
		});

		this.oncontextmenu = (): void => { this.clear(); };

		this.addGlobalListeners();
	}

	protected disconnectedCallback(): void {
		this.stop();
		this.removeGlobalListeners();
		this.detachLanguage?.();
		this.detachLanguage = null;
		this.oncontextmenu = null;
		this.pendingProgress.clear();
	}

	private detachLanguage: (() => void) | null = null;

	/** The texts of the recorder in the language of the interface. */
	private updateTexts = (): void => {
		if (this.isRecording) {
			this.labelElement.textContent = t("keyRecorder.recording");
			this.indicatorElement.textContent = t("keyRecorder.stop");
		} else {
			// Keys are shown in place of the label; without any, the label says so.
			if (this.labelElement.style.display !== "none") this.labelElement.textContent = t("keys.none");
			this.indicatorElement.textContent = t("keyRecorder.start");
		}
	};

	/** Asks the backend for a recording session. A recorder that was recording is stopped: the
	 * backend records for one at a time. The recorder shows as recording from the click on. */
	async start(): Promise<void> {
		if (this.isRecording) return;
		if (KeyRecorder.activeRecorder && KeyRecorder.activeRecorder !== this) KeyRecorder.activeRecorder.stop();
		KeyRecorder.activeRecorder = this;
		this.isPending = true;
		const gen = ++this.startGeneration;
		this.classList.add("recording");
		this.updateTexts();
		this.pendingProgress.clear();

		let uuid: string;
		try {
			uuid = await window.actions.startKeyRecordingSession();
		} catch (error) {
			// A start that was dropped while it waited is not an error of its own.
			if (gen !== this.startGeneration) return;
			this.isPending = false;
			this.currentRecordingSessionId = null;
			if (KeyRecorder.activeRecorder === this) KeyRecorder.activeRecorder = null;
			this.classList.remove("recording");
			this.updateTexts();
			this.pendingProgress.clear();
			// Said in the log, not thrown: the click that asked does not wait for it.
			console.warn(describeCommandError(error));
			// Loaded here, not at the top: the dialogs import the recorder.
			const fallback = t("errors.ipc.unknown");
			void import("../modals").then(({ MessageModal }) => new MessageModal(fallback, presentCommandError(error, fallback), true).open());
			return;
		}

		// Stopped, or dropped for another recorder, while the backend was asked: the session
		// it opened is closed, and nothing is recorded.
		if (gen !== this.startGeneration || !this.isConnected || KeyRecorder.activeRecorder !== this) {
			window.actions.stopKeyRecordingSession(uuid);
			return;
		}
		this.isPending = false;
		this.currentRecordingSessionId = uuid;
		// Keys pressed before the session was named to this recorder are shown from now on.
		const early = this.pendingProgress.get(uuid);
		this.pendingProgress.clear();
		this.updateTexts();
		if (early !== undefined) this.keys = early;
	}

	stop(): void {
		if (!this.isRecording) return;
		this.startGeneration++;
		this.pendingProgress.clear();
		const sessionId = this.currentRecordingSessionId;
		this.isPending = false;
		this.currentRecordingSessionId = null;
		if (KeyRecorder.activeRecorder === this) KeyRecorder.activeRecorder = null;
		this.classList.remove("recording");
		this.updateTexts();
		if (sessionId) window.actions.stopKeyRecordingSession(sessionId);
	}

	clear(): void {
		this.labelElement.style.display = "unset";
		this.keys = [];
		this._onClear.raise();
		const keyElements = this.querySelectorAll(".key");
		keyElements.forEach(e => e.remove());
	}

	private setDisplayedKeys(keys: string[]): void {
		const keyElements = this.querySelectorAll(".key");
		keyElements.forEach(e => e.remove());
		// Keys are shown in place of the label; without any, the label says so.
		if (keys.length === 0) {
			this.labelElement.style.display = "unset";
			this.updateTexts();
			return;
		}
		this.labelElement.style.display = "none";

		keys.forEach(key => {
			const keyE = document.createElement("span");
			keyE.textContent = key;
			keyE.classList.add("key");
			this.append(keyE);
		});
	}

	private addGlobalListeners(): void {
		window.events.keyRecordingProgress.addHandler(this.handleRecoringProgress);
	}

	private removeGlobalListeners(): void {
		window.events.keyRecordingProgress.removeHandler(this.handleRecoringProgress);
	}

	// Handlers

	private handleRecoringProgress = (args: KeyRecordingArgs): void => {
		if (args.uuid === this.currentRecordingSessionId) {
			this.keys = args.combination;
		} else if (this.isPending) {
			// Bounded: a backend that names no session to this recorder does not pile up here.
			if (this.pendingProgress.size >= 16) this.pendingProgress.clear();
			this.pendingProgress.set(args.uuid, args.combination);
		}
	};
}
