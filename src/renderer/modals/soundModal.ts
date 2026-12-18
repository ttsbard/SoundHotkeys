import { t } from "../../i18n";
import { presentCommandError } from "../../ipc/commandError";
import { ISoundData, IImportCleanupFailure } from "../../shared/models/dataInterfaces";
import { KeysRecordedArgs } from "../../shared/interfaces";
import { FileSelector, InfoBalloon, KeyRecorder, Slider, TextField, Toggler } from "../elements";
import { HotkeyConflictModal, MessageModal, Modal } from "../modals";
import showSourceCleanupFailures from "./sourceCleanupNotice";
import ImportAttempt from "../util/importAttempt";
import { confirmSoundDeletion } from "../util/soundDeletion";
import { applyReassignments, findHotkeyConflicts, HotkeyOwner } from "../util/hotkeyConflicts";
import { confirmDiscardChanges, sameKeySequence } from "../util/discardConfirmation";
import Utils from "../util/utils";

export default class SoundModal extends Modal {
	private nameElement!: TextField;
	private moveElement!: Toggler;
	private pathElement!: FileSelector;
	private volumeElement!: Slider;
	private keysElement!: KeyRecorder;
	private okButton!: HTMLButtonElement;
	private removeButton!: HTMLButtonElement;
	private importAttempt = new ImportAttempt();

	private _isSaved = false;
	private pendingSaveRetry = false;
	private loadedSound?: ISoundData;
	private isNew = false;
	private isInLinkedSoundboard = false;
	private parentUuid: string | null = null;
	private index?: number;
	/** The bindings a "Reassign" in the conflict dialog named, to clear once this form saves.
	 * While it does not, nothing outside the form changes: a cancelled form leaves them as they
	 * are. A recording that ends replaces the plan, and so does a cleared field. */
	private pendingReassignments: HotkeyOwner[] = [];
	/** True while the conflict dialog is open on top: the editor must not react to Escape, so
	 * the first one answers the dialog alone. */
	private resolvingConflict = false;
	/** True while the deletion confirmation is open on top: the editor must not react to
	 * Escape, so the first one answers the dialog alone. */
	private confirmingDeletion = false;
	private confirmingDiscard = false;

	constructor() { super(false); }

	public get isSaved(): boolean { return this._isSaved; }

	public async openForAdd(path: string, parentUuid: string | null, index?: number): Promise<string | null> {
		const sounds = await window.actions.getSoundDataFromPaths([path]);
		this.modalTitle = t("sound.add");
		this.loadedSound = sounds[0]!;
		this.parentUuid = parentUuid;
		this.index = index;
		this.isNew = true;

		await super.open();
		return this.isSaved ? this.parentUuid : null; // This is set on save.
	}

	/** Opens the editor of the sound. `parentUuid` is the container the editor is opened
	 * from, when the caller knows it: the deletion confirmation names the group the sound
	 * is deleted from. */
	public async openForEdit(uuid: string, parentUuid?: string | null): Promise<void> {
		const playable = await window.actions.getPlayable(uuid);
		if (!playable) throw Error(`Playable with uuid ${uuid} could not be found.`);
		if (playable.data.isGroup) throw Error(`Cannot edit a group with the SoundModal.`);

		this.modalTitle = t("sound.edit");
		this.loadedSound = playable.data as ISoundData;
		this.parentUuid = parentUuid ?? null;
		this.isNew = false;
		this.isInLinkedSoundboard = playable.isInLinkedSoundboard;

		await super.open();
	}

	protected canCloseWithKey(): boolean {
		return !this.keysElement.isRecording && !this.resolvingConflict && !this.confirmingDeletion && !this.confirmingDiscard;
	}

	protected canCloseWithBackdrop(): boolean {
		return false;
	}

	protected requestClose(): void {
		if (!this.hasUnsavedChanges()) {
			this.close();
			return;
		}
		if (this.confirmingDiscard) return;
		this.confirmingDiscard = true;
		void confirmDiscardChanges()
			.then(confirmed => {
				if (confirmed) this.close();
			})
			.finally(() => {
				this.confirmingDiscard = false;
			});
	}

	private hasUnsavedChanges(): boolean {
		if (!this.loadedSound) return false;
		return this.nameElement.value !== this.loadedSound.name
			|| this.pathElement.value !== this.loadedSound.path
			|| Math.abs(this.volumeElement.value - this.loadedSound.volume) > 1e-6
			|| !sameKeySequence(this.keysElement.keys, this.loadedSound.keys)
			|| (this.isNew && this.moveElement.isOn);
	}

	protected connectedCallback(): void {
		super.connectedCallback();
		this.update();
	}

	protected getContent(): HTMLElement[] {
		this.nameElement = new TextField(t("field.name"));
		this.moveElement = new Toggler(t("sound.move"), new InfoBalloon(t("sound.move.info"), "top"));
		this.pathElement = new FileSelector(t("sound.path"), "sound");
		this.volumeElement = new Slider(Utils.volumeLabelGenerator, 1);
		this.volumeElement.step = 0.01;
		this.keysElement = new KeyRecorder();

		this.pathElement.onValueChanged.addHandler(async v => {
			if (!this.nameElement.value) {
				const name = await window.actions.getNameFromPath(v);
				this.nameElement.value = name;
			}
		});

		// What the recording heard is the draft of the field: whether it may stay is said now,
		// not on the save.
		this.keysElement.onRecorded.addHandler(({ keys, previousKeys }: KeysRecordedArgs) => {
			void this.resolveKeysRecorded(keys, previousKeys);
		});
		this.keysElement.onClear.addHandler(() => { this.pendingReassignments = []; });

		return [
			this.nameElement,
			this.moveElement,
			this.pathElement,
			Modal.getLabel(t("field.volume")),
			this.volumeElement,
			Modal.getLabel(t("field.hotkey")),
			this.keysElement,
		];
	}

	protected getFooterButtons(): HTMLButtonElement[] {
		this.okButton = Modal.getButton("ok", () => { void this.save(); }, false, false);
		this.removeButton = Modal.getButton(t("common.delete"), () => { void this.removeSound(); }, true, true);

		const buttons = [
			this.removeButton,
			Modal.getButton(t("common.close"), () => { this.requestClose(); }, false, false),
			this.okButton
		];

		return buttons;
	}

	private update(): void {
		if (!this.loadedSound) throw Error("Calling openForAdd or openForEdit is required.");

		this.nameElement.value = this.loadedSound.name;
		this.pathElement.value = this.loadedSound.path;
		this.volumeElement.value = this.loadedSound.volume;
		this.keysElement.keys = this.loadedSound.keys;

		this.moveElement.style.display = this.isNew ? "" : "none";
		this.pathElement.style.display = !this.isInLinkedSoundboard ? "" : "none";
		this.removeButton.style.display = this.isNew || this.isInLinkedSoundboard ? "none" : "";

		this.okButton.textContent = this.isNew ? t("common.add") : t("common.save");
	}

	/** A recording ended and the field holds what it heard: what else holds the combination
	 * says whether it can stay. The plan made for the combination before is off either way:
	 * the field holds a new one now, or nothing. */
	private async resolveKeysRecorded(keys: number[], previousKeys: number[]): Promise<void> {
		if (!this.loadedSound) return;
		this.pendingReassignments = [];
		if (keys.length === 0) return;
		const conflicts = await findHotkeyConflicts(keys, { kind: "playable", uuid: this.loadedSound.uuid });
		if (conflicts.length === 0) return;

		// While the question is up, the editor does not answer Escape: the first one goes to
		// the dialog alone, as an answer of "Cancel".
		this.resolvingConflict = true;
		try {
			const choice = await new HotkeyConflictModal(keys, conflicts).ask();
			if (choice === "reassign") this.pendingReassignments = conflicts;
			else if (choice === "cancel") this.keysElement.keys = previousKeys;
		} finally {
			this.resolvingConflict = false;
		}
	}

	private async validate(finalPath: string | null): Promise<boolean> {
		let valid = true;
		if (!this.nameElement.value || !this.nameElement.value.trim()) {
			this.nameElement.warn();
			valid = false;
		}

		if (!finalPath) {
			this.pathElement.warn();
			valid = false;
		}

		return valid;
	}

	private async save(): Promise<void> {
		if (!this.loadedSound) throw Error("Calling openForAdd or openForEdit is required.");

		const path = await window.actions.parsePath(this.pathElement.value);
		if (!await this.validate(path) || !path) return;

		this.loadedSound.name = this.nameElement.value;
		this.loadedSound.path = path;
		this.loadedSound.volume = this.volumeElement.value;
		this.loadedSound.keys = this.keysElement.keys;

		let cleanupFailures: IImportCleanupFailure[] | undefined;
		if (this.isNew) {
			try {
				if (this.pendingSaveRetry) {
					await window.actions.saveSoundboards();
					this.pendingSaveRetry = false;
				} else {
					const operationId = this.importAttempt.for([this.loadedSound, this.parentUuid, this.moveElement.isOn, this.index]);
					const result = await window.actions.addSounds(
						[this.loadedSound], this.parentUuid, this.moveElement.isOn, this.index, operationId);
					if (result.status === "moveFailed") return;
					this.parentUuid = result.containerUuid;
					if (result.status === "saveFailed") {
						this.pendingSaveRetry = true;
						void new MessageModal(t("errors.library.saveFailed"), result.error, true).open();
						return;
					}
					cleanupFailures = result.cleanupFailures;
				}
			} catch (error) {
				void new MessageModal(t("errors.sounds.addFailed"), presentCommandError(error, t("errors.sounds.addFailed")), true).open();
				return;
			}
		} else {
			try {
				await window.actions.editPlayable(this.loadedSound);
			} catch (error) {
				void new MessageModal(t("errors.library.saveFailed"), presentCommandError(error, t("errors.library.saveFailed")), true).open();
				return;
			}
		}

		// The sound is saved: the bindings a "Reassign" named can go now. One that fails is
		// said, and the form closes all the same — its own change has gone through.
		const reassignments = this.pendingReassignments;
		this.pendingReassignments = [];
		if (reassignments.length > 0) {
			try {
				await applyReassignments(reassignments);
			} catch (error) {
				void new MessageModal(t("errors.library.saveFailed"), presentCommandError(error, t("errors.library.saveFailed")), true).open();
			}
		}

		this._isSaved = true;
		this.close();
		if (this.isNew && cleanupFailures?.length) showSourceCleanupFailures(cleanupFailures);
	}

	/** Deletes the sound after its confirmation, which names the sound and the group it is
	 * deleted from, when the editor knows the parent. Cancelling leaves the editor and the
	 * sound unchanged. */
	private async removeSound(): Promise<void> {
		if (!this.loadedSound) throw Error("Calling openForAdd or openForEdit is required.");
		// One question at a time: a second click while the question opens changes nothing,
		// for the first question alone answers the deletion.
		if (this.confirmingDeletion) return;
		this.confirmingDeletion = true;
		let confirmed: boolean;
		try {
			confirmed = await confirmSoundDeletion(this.loadedSound, await this.parentGroupName());
		} finally {
			this.confirmingDeletion = false;
		}
		if (!confirmed) return;
		try {
			await window.actions.deletePlayable(this.loadedSound.uuid);
		} catch (error) {
			void new MessageModal(t("errors.library.saveFailed"), presentCommandError(error, t("errors.library.saveFailed")), true).open();
			return;
		}
		this.close();
	}

	/** The name of the group the sound is in, read at the moment of the deletion so a
	 * rename is not missed. The soundboard at the root is not a playable and names no
	 * group: the confirmation then speaks of the sound alone. */
	private async parentGroupName(): Promise<string | undefined> {
		if (!this.parentUuid) return undefined;
		const parent = await window.actions.getPlayable(this.parentUuid);
		return parent?.data.isGroup ? parent.data.name : undefined;
	}
}
