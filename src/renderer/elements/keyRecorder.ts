import { recordingCode } from "../../shared/recordingCode";
import Keys from "../../shared/keys";
import { Event, ExposedEvent } from "../../shared/events";
import { KeyRecordingArgs, KeyRecordingSession, KeysRecordedArgs } from "../../shared/interfaces";
import { bindLanguage, t } from "../../i18n";
import { describeCommandError, presentCommandError } from "../../ipc/commandError";
import { showErrorModal } from "../util/errorModal";

export default class KeyRecorder extends HTMLElement {
	/** The recorder that last asked for a session: the backend records for one at a time. */
	private static activeRecorder: KeyRecorder | null = null;
	public static get hasActiveRecorder(): boolean { return KeyRecorder.activeRecorder != null; }

	/** The recorder waiting for the keyup of an Escape that was still down as its recording
	 * ended, if there is one. */
	private static escapeKeyUpOwner: KeyRecorder | null = null;

	/** Stops the recorder that holds a session, if there is one: the window lost the focus,
	 * and the backend stops the recording with it (`WindowEvent::Focused`). The keyup of an
	 * Escape that is down goes to another window now: nothing is left to swallow. */
	public static stopActive(): void {
		KeyRecorder.activeRecorder?.stop();
		KeyRecorder.escapeKeyUpOwner?.takeEscapeKeyUpOff();
	}

	private labelElement!: HTMLSpanElement;
	private actions!: HTMLSpanElement;
	private indicatorButton!: HTMLButtonElement;
	private clearButton!: HTMLButtonElement;

	private currentRecordingSessionId: string | null = null;
	/** The keys heard while the recording runs. They are a preview only: the field takes
	 * them in when the recording ends by itself, and drops them when it is cancelled. */
	private recordingPreview: number[] = [];
	/** What the field held when the recording began: a cancelled recording gives it back. */
	private valueBeforeRecording: number[] = [];
	/** Asked for a session, which the backend has not answered yet. */
	private isPending = false;
	/** Bumped whenever a start is dropped: an answer that comes after is for a session to close. */
	private startGeneration = 0;
	/** Progress of sessions the backend has not named to this recorder yet, by session. */
	private readonly pendingProgress = new Map<string, KeyRecordingArgs>();

	// With a native hook (`hookAvailable: true`), the backend drives `recordingPreview` and
	// completion; without one (`hookAvailable: false`), the focused webview collects the chord.
	private source: "waiting" | "hook" | "page" = "waiting";
	private cancelRequested = false;
	/** The keys the webview saw go down, by the physical key. The code is the one the key had
	 * as it went down: a key of the numeric keypad comes up under another when Num Lock was
	 * toggled under it. */
	private readonly held = new Map<string, number>();
	/** A key came up already: keys that go down afterwards are no part of the recording. */
	private latched = false;
	/** An Escape the recorder saw go down is still down. Its keyup is the recorder's all the
	 * same once the recording is over, or the form around would read it as a close. */
	private escapeDown = false;
	private sawEscape = false;
	private escapeTimer?: number;
	private fallbackTimer?: number;
	private nativeProgress = false;

	private _onClear = new Event<void>;
	get onClear(): ExposedEvent<void> { return this._onClear.expose(); }

	/** Raised when a recording ends by itself: the field holds the combination it heard, and
	 * the form around it can take the new value in without waiting for a save. The combination
	 * the field held when the recording began goes with it, so the form can give it back when
	 * the new one is given up. */
	private _onRecorded = new Event<KeysRecordedArgs>();
	get onRecorded(): ExposedEvent<KeysRecordedArgs> { return this._onRecorded.expose(); }

	private _keys: number[] = [];
	get keys(): number[] {
		return this._keys;
	}
	set keys(keys: number[]) {
		this._keys = [...keys];
		if (this.isConnected) this.render();
	}

	get isRecording(): boolean { return this.currentRecordingSessionId != null || this.isPending; }

	protected connectedCallback(): void {
		const label = document.createElement("span");
		label.classList.add("keyrecorder-label");
		this.labelElement = label;

		const clear = document.createElement("button");
		clear.type = "button";
		clear.classList.add("keyrecorder-clear");
		// Clearing is the button's own work: this click must not reach the field, which
		// would read it as the start of a recording.
		clear.addEventListener("click", e => {
			e.stopPropagation();
			this.clear();
		});
		this.clearButton = clear;

		const indicator = document.createElement("button");
		indicator.type = "button";
		indicator.classList.add("keyrecorder-indicator");
		this.indicatorButton = indicator;

		this.actions = document.createElement("span");
		this.actions.classList.add("keyrecorder-actions");
		this.actions.append(clear, indicator);
		this.append(label, this.actions);

		// The whole field is one control: a click on it starts a recording, or stops the one
		// that runs. The clear button above does not bubble its click here.
		this.addEventListener("click", () => {
			if (this.isRecording) this.stop();
			else void this.start();
		});

		this.render();
		this.detachLanguage = bindLanguage(this.render);

		this.addGlobalListeners();
	}

	protected disconnectedCallback(): void {
		this.stop();
		this.takeEscapeKeyUpOff();
		this.removeGlobalListeners();
		this.detachLanguage?.();
		this.detachLanguage = null;
		this.pendingProgress.clear();
	}

	private detachLanguage: (() => void) | null = null;

	/** Lays the field out for the state it is in: what it asks for or holds, and its buttons. */
	private render = (): void => {
		// While the recording runs, the keys heard so far are the ones shown: the value of
		// the field is what it was before, until the recording is over.
		const shown = Keys.toKeyStringArray(this.isRecording ? this.recordingPreview : this._keys);

		// The label says what is asked of the user while the recording runs; what the field
		// holds otherwise, or that it holds nothing.
		if (this.isRecording) {
			this.labelElement.textContent = t("keyRecorder.recording");
			this.labelElement.style.display = shown.length ? "none" : "unset";
		} else if (this._keys.length === 0) {
			this.labelElement.textContent = t("keys.none");
			this.labelElement.style.display = "unset";
		} else {
			this.labelElement.style.display = "none";
		}

		this.setChips(shown);

		// Clearing is offered only when there is something to clear, and no keys are heard.
		// While the recording runs the button keeps its place unseen: the keys stay in one
		// area with a right edge that does not move.
		this.clearButton.style.display = !this.isRecording && this._keys.length === 0 ? "none" : "unset";
		this.clearButton.style.visibility = this.isRecording ? "hidden" : "visible";
		this.clearButton.textContent = t("keyRecorder.clear");
		// The button of the field starts a recording, or cancels the one that runs.
		this.indicatorButton.textContent = this.isRecording
			? t("keyRecorder.cancel")
			: this._keys.length > 0 ? t("keyRecorder.change") : t("keyRecorder.assign");
	};

	/** Replaces the shown key caps with these names. They sit between the label and the
	 * buttons: a field of a few keys keeps them in one line, and wraps when it is narrow. */
	private setChips(names: string[]): void {
		this.querySelectorAll(".key").forEach(e => e.remove());
		for (const name of names) {
			const chip = document.createElement("span");
			chip.textContent = name;
			chip.classList.add("key");
			this.insertBefore(chip, this.actions);
		}
	}

	/** Asks the backend for a recording session. A recorder that was recording is stopped: the
	 * backend records for one at a time. The recorder shows as recording from the click on. */
	async start(): Promise<void> {
		if (this.isRecording) return;
		if (KeyRecorder.activeRecorder && KeyRecorder.activeRecorder !== this) KeyRecorder.activeRecorder.stop();
		KeyRecorder.activeRecorder = this;
		this.isPending = true;
		const gen = ++this.startGeneration;
		// A recording that does not end by itself gives this back: the click asked to change
		// what the field holds, not to lose it.
		this.valueBeforeRecording = [...this._keys];
		this.classList.add("recording");
		// The capture owns the keys from now on: the keyup of an Escape left over from a
		// recording before is its.
		KeyRecorder.escapeKeyUpOwner?.takeEscapeKeyUpOff();
		this.sawEscape = false;
		this.nativeProgress = false;
		this.source = "waiting";
		this.setKeyboardCapture(true);
		this.render();
		this.pendingProgress.clear();

		let session: KeyRecordingSession;
		try {
			session = await window.actions.startKeyRecordingSession();
		} catch (error) {
			// A start that was dropped while it waited is not an error of its own.
			if (gen !== this.startGeneration) return;
			this.finishCancel();
			// Said in the log, not thrown: the click that asked does not wait for it.
			console.warn(describeCommandError(error));
			const fallback = t("errors.ipc.unknown");
			showErrorModal(fallback, presentCommandError(error, fallback));
			return;
		}

		// Stopped, or dropped for another recorder, while the backend was asked: the session
		// it opened is closed, and nothing is recorded.
		if (gen !== this.startGeneration || !this.isConnected || KeyRecorder.activeRecorder !== this) {
			// Not waited for, and never left hanging: a stop that fails or comes too late is
			// not the click's business.
			this.closeSession(session.sessionId);
			return;
		}
		this.isPending = false;
		this.currentRecordingSessionId = session.sessionId;
		if (this.cancelRequested) {
			this.stop();
			return;
		}
		// From here on the session has its one judge. What the webview saw of the keys before
		// is not the session's: the session started after them.
		this.source = session.hookAvailable ? "hook" : "page";
		this.held.clear();
		this.latched = false;
		// Keys the hook reported before the session was named to this recorder are shown from now on.
		const early = this.pendingProgress.get(session.sessionId);
		this.pendingProgress.clear();
		if (early !== undefined) this.applyProgress(early);
	}

	/** Cancels the recording: the field is what it was before it began, and the session the
	 * backend holds for it is closed. */
	stop(): void {
		if (!this.isRecording) return;
		const sessionId = this.currentRecordingSessionId;
		this.finishCancel();
		this.closeSession(sessionId);
	}

	/** Empties the field: the form around it saves the binding no more unless the user says so. */
	clear(): void {
		this.keys = [];
		this._onClear.raise();
	}

	//#region The keys of the page

	/** Keeps the keys of the page from the page while the recording runs: they are the
	 * recorder's, so a text field does not type them and a shortcut does not fire. Where no
	 * hook reports the keys, the recorder reads them here too. */
	private setKeyboardCapture(on: boolean): void {
		this.held.clear();
		this.latched = false;
		this.escapeDown = false;
		this.cancelRequested = false;
		if (on) {
			document.addEventListener("keydown", this.handleKeyDown, true);
			document.addEventListener("keyup", this.handleKeyUp, true);
		} else {
			document.removeEventListener("keydown", this.handleKeyDown, true);
			document.removeEventListener("keyup", this.handleKeyUp, true);
		}
	}

	private handleKeyDown = (e: KeyboardEvent): void => {
		e.preventDefault();
		e.stopImmediatePropagation();
		if (e.key === "Escape") {
			this.sawEscape = true;
			this.escapeDown = true;
			// The first Escape cancels only the recording: the form around never reads it.
			// With a native hook (`source === "hook"`), the hook itself cancels the session;
			// without one (`source === "page"`), the webview stops it here.
			if (!e.repeat) {
				if (this.isPending) this.cancelRequested = true;
				else if (this.source === "page") this.stop();
				else this.deferFallback(() => this.stop());
			}
			return;
		}
		if (this.sawEscape || this.cancelRequested || this.isPending || e.repeat) return;
		const code = recordingCode(e);
		if (code === undefined) return;
		if (this.latched && !this.held.size) return;
		this.held.set(e.code, code);
		// Preview keydown immediately, even when native events are still in transit.
		if (!this.latched && this.held.size >= this.recordingPreview.length) {
			this.recordingPreview = [...this.held.values()];
			this.render();
		}
	};

	private handleKeyUp = (e: KeyboardEvent): void => {
		e.preventDefault();
		e.stopImmediatePropagation();
		if (e.key === "Escape") {
			this.escapeDown = false;
			return;
		}
		if (this.sawEscape || this.cancelRequested || this.isPending) return;
		// The key that went down comes up, whatever it is called now that Num Lock changed.
		if (!this.held.delete(e.code)) return;
		this.latched = true;
		if (this.held.size) return;
		if (this.source === "hook") {
			this.deferFallback(() => {
				if (!this.nativeProgress) this.commitLocal();
			});
		} else this.commitLocal();
	};

	// Windows can silently remove a low-level hook. Give native reports priority.
	private deferFallback(action: () => void): void {
		window.clearTimeout(this.fallbackTimer);
		this.fallbackTimer = window.setTimeout(action, 300);
	}

	private commitLocal(): void {
		// Every key is back up: the recording is over, and the backend's session with it.
		const sessionId = this.currentRecordingSessionId;
		this.finishCommit(this.recordingPreview);
		this.closeSession(sessionId);
	}

	/** The keyup of an Escape that was still down as the recording ended. It is the recorder's
	 * all the same — the first Escape cancels the recording alone, and neither the form nor the
	 * dialog around the field reads it as a close — and this listener leaves with it. */
	private swallowEscapeKeyUp = (e: KeyboardEvent): void => {
		if (e.key !== "Escape") return;
		e.preventDefault();
		e.stopImmediatePropagation();
		this.takeEscapeKeyUpOff();
	};

	/** Leaves the keyup of an Escape to the page: it came, or it went to another window, or the
	 * recorder is gone. */
	private takeEscapeKeyUpOff(): void {
		if (KeyRecorder.escapeKeyUpOwner !== this) return;
		window.clearTimeout(this.escapeTimer);
		KeyRecorder.escapeKeyUpOwner = null;
		document.removeEventListener("keyup", this.swallowEscapeKeyUp, true);
	}

	//#endregion

	//#region What the backend reports

	private handleRecordingProgress = (args: KeyRecordingArgs): void => {
		if (args.uuid === this.currentRecordingSessionId) {
			this.applyProgress(args);
		} else if (this.isPending) {
			// Bounded: a backend that names no session to this recorder does not pile up here.
			if (this.pendingProgress.size >= 16) this.pendingProgress.clear();
			this.pendingProgress.set(args.uuid, args);
		}
	};

	/** What a report of the session does. While the session runs it says what is down — where
	 * the hook reports the keys, for they are what it records. The final report ends the
	 * recording, whichever judge made it: nothing ends it a second time, and the session is the
	 * backend's to have closed already. */
	private applyProgress(args: KeyRecordingArgs): void {
		if (args.cancelled) {
			// Native cancellation can arrive before WebView delivers even the keydown.
			if (this.source === "hook" && !this.sawEscape) {
				this.escapeDown = true;
				this.escapeTimer = window.setTimeout(() => this.takeEscapeKeyUpOff(), 500);
			}
			this.finishCancel();
			return;
		}
		if (args.completed) {
			this.finishCommit(args.combination);
			return;
		}
		if (this.source === "hook") {
			this.nativeProgress = true;
			// A delayed modifier-only report must not erase a newer local chord.
			if (args.combination.length < this.held.size) return;
			this.recordingPreview = [...args.combination];
			this.render();
		}
	};

	//#endregion

	//#region How a recording ends

	/** The recording kept a combination: the field holds it, and the form around is told. */
	private finishCommit(combination: number[]): void {
		const previousKeys = [...this.valueBeforeRecording];
		this.becomeIdle();
		this.recordingPreview = [];
		this._keys = [...combination];
		this.render();
		this._onRecorded.raise({ keys: [...this._keys], previousKeys });
	}

	/** The recording was given up: the field is what it held before. */
	private finishCancel(): void {
		this.becomeIdle();
		this.recordingPreview = [];
		this._keys = [...this.valueBeforeRecording];
		this.render();
	}

	/** The recording is over, one way or the other: the session is not the recorder's anymore,
	 * so nothing can end it twice, and the keys of the page are the page's again — but for the
	 * keyup of an Escape that is still down. */
	private becomeIdle(): void {
		window.clearTimeout(this.fallbackTimer);
		this.startGeneration++;
		this.pendingProgress.clear();
		this.isPending = false;
		this.currentRecordingSessionId = null;
		if (KeyRecorder.activeRecorder === this) KeyRecorder.activeRecorder = null;
		this.classList.remove("recording");
		const escapeStillDown = this.escapeDown;
		this.setKeyboardCapture(false);
		if (escapeStillDown) {
			KeyRecorder.escapeKeyUpOwner = this;
			document.addEventListener("keyup", this.swallowEscapeKeyUp, true);
		}
	}

	/** Closes the session on the backend's side. Not waited for, and never left hanging: a stop
	 * that fails or comes too late is no one's business. The backend answers it with the report
	 * that ends the session, which a recorder done with it does not hear. */
	private closeSession(sessionId: string | null): void {
		if (!sessionId) return;
		void Promise.resolve(window.actions.stopKeyRecordingSession(sessionId)).catch(() => { /* Expected. */ });
	}

	//#endregion

	private addGlobalListeners(): void {
		window.events.keyRecordingProgress.addHandler(this.handleRecordingProgress);
	}

	private removeGlobalListeners(): void {
		window.events.keyRecordingProgress.removeHandler(this.handleRecordingProgress);
	}
}
