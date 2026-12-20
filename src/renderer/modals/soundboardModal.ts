import { t } from "../../i18n";
import { presentCommandError } from "../../ipc/commandError";
import { KeysRecordedArgs } from "../../shared/interfaces";
import { ISoundboardData } from "../../shared/models/dataInterfaces";
import { FileSelector, KeyRecorder, Slider, TextField } from "../elements";
import { HotkeyConflictModal, MessageModal, Modal } from "../modals";
import { confirmDiscardChanges, sameKeySequence } from "../util/discardConfirmation";
import Utils from "../util/utils";

export default class SoundboardModal extends Modal {
	private nameElement!: TextField;
	private keysElement!: KeyRecorder;
	private volumeElement!: Slider;
	private folderElement!: FileSelector;
	private okButton!: HTMLButtonElement;
	private removeButton!: HTMLButtonElement;

	private loadedSoundboard?: ISoundboardData;
	private isNew = false;
	private canRemove = false;
	private saving = false;
	/** True while the conflict dialog is open on top: the editor must not react to Escape, so
	 * the first one answers the dialog alone. */
	private resolvingConflict = false;
	private confirmingDiscard = false;

	constructor() { super(false); }

	public async openForAdd(): Promise<void> {
		const sb = await window.actions.getNewSoundboard();
		this.modalTitle = t("soundboard.add");
		this.loadedSoundboard = sb;
		this.isNew = true;
		this.canRemove = false;

		await super.open();
	}

	public async openForEdit(uuid: string): Promise<void> {
		const soundboard = await window.actions.getSoundboard(uuid);
		this.loadedSoundboard = soundboard.soundboard;
		this.canRemove = !soundboard.isAlone;
		this.isNew = false;
		this.modalTitle = t("soundboard.edit");

		await super.open();
	}

	protected connectedCallback(): void {
		super.connectedCallback();
		this.update();
	}

	protected getContent(): HTMLElement[] {
		this.nameElement = new TextField(t("field.name"));
		this.keysElement = new KeyRecorder();
		this.volumeElement = new Slider(Utils.volumeLabelGenerator, 1);
		this.volumeElement.step = 0.01;
		this.folderElement = new FileSelector(t("soundboard.linkedFolder"), "folder");

		this.folderElement.onValueChanged.addHandler(async () => {
			if (!this.nameElement.value) {
				const name = await window.actions.getNameFromPath(this.folderElement.value);
				this.nameElement.value = name;
			}
		});

		// What the recording heard is the draft of the field: whether it may stay is said now,
		// not on the save.
		this.keysElement.onRecorded.addHandler(({ previousKeys }: KeysRecordedArgs) => {
			void this.resolveKeysRecorded(previousKeys);
		});

		return [
			this.nameElement,
			this.folderElement,
			Modal.getLabel(t("field.volume")),
			this.volumeElement,
			Modal.getLabel(t("field.hotkey")),
			this.keysElement,
		];
	}

	protected getFooterButtons(): HTMLButtonElement[] {
		this.okButton = Modal.getButton("save", () => { void this.save(); });
		this.removeButton = Modal.getButton(t("common.remove"), () => { void this.removeSoundboard(); }, true, true);

		return [
			this.removeButton,
			Modal.getButton(t("common.close"), () => { this.requestClose(); }),
			this.okButton,
		];
	}

	protected canCloseWithKey(): boolean {
		return !this.keysElement.isRecording && !this.resolvingConflict && !this.confirmingDiscard;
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
		if (!this.loadedSoundboard) return false;
		return this.nameElement.value !== this.loadedSoundboard.name
			|| (this.folderElement.value || "") !== (this.loadedSoundboard.linkedFolder || "")
			|| Math.abs(this.volumeElement.value - this.loadedSoundboard.volume) > 1e-6
			|| !sameKeySequence(this.keysElement.keys, this.loadedSoundboard.keys);
	}

	private update(): void {
		if (!this.loadedSoundboard) throw Error("Calling openForAdd or openForEdit is required.");

		this.nameElement.value = this.loadedSoundboard.name;
		this.keysElement.keys = this.loadedSoundboard.keys;
		this.volumeElement.value = this.loadedSoundboard.volume;
		if (this.loadedSoundboard.linkedFolder) this.folderElement.value = this.loadedSoundboard.linkedFolder;

		const displaysFolderField = this.loadedSoundboard.linkedFolder || !this.loadedSoundboard.hasSounds;
		this.folderElement.style.display = displaysFolderField ? "" : "none";

		this.okButton.textContent = this.isNew ? t("common.add") : t("common.save");
		this.removeButton.style.display = !this.canRemove || this.isNew ? "none" : "";
	}

	private async resolveKeysRecorded(previousKeys: number[]): Promise<void> {
		if (!this.loadedSoundboard) return;
		this.resolvingConflict = true;
		try {
			await HotkeyConflictModal.checkDraft(this.keysElement, { kind: "soundboard", uuid: this.loadedSoundboard.uuid }, previousKeys);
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

		const isEmpty = this.folderElement.value === "";
		if (!isEmpty && finalPath === null) {
			this.folderElement.warn();
			valid = false;
		}

		return valid;
	}

	private async save(): Promise<void> {
		if (this.resolvingConflict || this.keysElement.isRecording) return;
		if (!this.loadedSoundboard || this.saving) return;

		// One save at a time, from the parsing of the path until the backend answered.
		this.saving = true;
		this.okButton.disabled = true;
		try {
			const path = await window.actions.parsePath(this.folderElement.value);
			if (! await this.validate(path)) return;

			this.loadedSoundboard.name = this.nameElement.value;
			this.loadedSoundboard.keys = this.keysElement.keys;
			this.loadedSoundboard.volume = this.volumeElement.value;
			this.loadedSoundboard.linkedFolder = this.folderElement.value ? path : null;

			try {
				await (this.isNew ? window.actions.addSoundboard(this.loadedSoundboard) : window.actions.editSoundboard(this.loadedSoundboard));
			} catch (error) {
				void new MessageModal(t("errors.library.saveFailed"), presentCommandError(error, t("errors.library.saveFailed")), true).open();
				return;
			}

			this.close();
		} finally {
			this.saving = false;
			this.okButton.disabled = false;
		}
	}

	private async removeSoundboard(): Promise<void> {
		if (!this.loadedSoundboard) throw Error("Calling openForAdd or openForEdit is required.");
		try {
			await window.actions.deleteSoundboard(this.loadedSoundboard.uuid);
		} catch (error) {
			void new MessageModal(t("errors.library.saveFailed"), presentCommandError(error, t("errors.library.saveFailed")), true).open();
			return;
		}
		this.close();
	}
}
