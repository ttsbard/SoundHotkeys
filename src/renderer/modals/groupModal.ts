import { t } from "../../i18n";
import { presentCommandError } from "../../ipc/commandError";
import { KeysRecordedArgs } from "../../shared/interfaces";
import { GroupBusyPolicy, GroupMode, IGroupData } from "../../shared/models/dataInterfaces";
import { Dropdown, KeyRecorder, Slider, TextField } from "../elements";
import { DropDownItem } from "../elements/dropdown";
import { HotkeyConflictModal, MessageModal, Modal } from "../modals";
import { confirmGroupDeletion, confirmGroupUngroup } from "../util/groupDeletion";
import { confirmDiscardChanges, sameKeySequence } from "../util/discardConfirmation";
import Utils from "../util/utils";

export default class GroupModal extends Modal {
	private nameElement!: TextField;
	private modeElement!: Dropdown;
	private busyPolicyElement!: Dropdown;
	private volumeElement!: Slider;
	private keysElement!: KeyRecorder;
	private okButton!: HTMLButtonElement;
	private removeButton!: HTMLButtonElement;
	private ungroupButton!: HTMLButtonElement;

	private loadedGroup?: IGroupData;
	private isInLinkedSoundboard = false;
	/** True while the delete confirmation is open on top: the editor must not
	react to Escape, so a cancelled deletion leaves it open. */
	private confirmingDeletion = false;
	private confirmingDiscard = false;
	/** True while the conflict dialog is open on top: the editor must not react to Escape, so
	 * the first one answers the dialog alone. */
	private resolvingConflict = false;

	constructor() {
		super(false);
		this.modalTitle = t("group.edit");
	}

	public async openForEdit(uuid: string): Promise<void> {
		const playable = await window.actions.getPlayable(uuid);
		if (!playable) throw Error(`Playable with uuid ${uuid} could not be found.`);
		if (!playable.data.isGroup) throw Error(`Cannot edit a non-group playable with the GroupModal.`);

		this.loadedGroup = playable.data as IGroupData;
		this.isInLinkedSoundboard = playable.isInLinkedSoundboard;

		await super.open();
	}

	protected canCloseWithKey(): boolean {
		return !this.keysElement.isRecording && !this.confirmingDeletion && !this.resolvingConflict && !this.confirmingDiscard;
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
		if (!this.loadedGroup) return false;
		const mode = (this.modeElement.selectedItem?.value as GroupMode | undefined) ?? this.loadedGroup.mode;
		const busyPolicy = (this.busyPolicyElement.selectedItem?.value as GroupBusyPolicy | undefined)
			?? this.loadedGroup.busyPolicy;
		return this.nameElement.value !== this.loadedGroup.name
			|| mode !== this.loadedGroup.mode
			|| busyPolicy !== this.loadedGroup.busyPolicy
			|| Math.abs(this.volumeElement.value - this.loadedGroup.volume) > 1e-6
			|| !sameKeySequence(this.keysElement.keys, this.loadedGroup.keys);
	}

	protected connectedCallback(): void {
		super.connectedCallback();
		this.update();
	}

	protected getContent(): HTMLElement[] {
		this.nameElement = new TextField(t("field.name"));
		this.modeElement = new Dropdown();
		this.busyPolicyElement = new Dropdown();
		this.volumeElement = new Slider(Utils.volumeLabelGenerator, 1);
		this.volumeElement.step = 0.01;
		this.keysElement = new KeyRecorder();

		// What the recording heard is the draft of the field: whether it may stay is said now,
		// not on the save.
		this.keysElement.onRecorded.addHandler(({ previousKeys }: KeysRecordedArgs) => {
			void this.resolveKeysRecorded(previousKeys);
		});

		return [
			this.nameElement,
			this.modeElement,
			this.busyPolicyElement,
			Modal.getLabel(t("field.volume")),
			this.volumeElement,
			Modal.getLabel(t("field.hotkey")),
			this.keysElement,
		];
	}

	protected getFooterButtons(): HTMLButtonElement[] {
		this.okButton = Modal.getButton("ok", () => { void this.save(); }, false, false);
		this.removeButton = Modal.getButton(t("common.remove"), () => { void this.removeGroup(); }, true, true);
		this.ungroupButton = Modal.getButton(t("group.ungroup"), () => { void this.ungroup(); }, true, false);

		return [
			this.ungroupButton,
			this.removeButton,
			Modal.getButton(t("common.close"), () => { this.requestClose(); }, false, false),
			this.okButton
		];
	}

	private update(): void {
		if (!this.loadedGroup) throw Error("Calling openForEdit is required.");

		this.modeElement.addItems(
			new DropDownItem(t("groupMode.random"), "random"),
			new DropDownItem(t("groupMode.sequence"), "sequence"),
			new DropDownItem(t("groupMode.first"), "first"),
			new DropDownItem(t("groupMode.combine"), "combine"),
			new DropDownItem(t("groupMode.shuffle"), "shuffle"),
		);

		this.busyPolicyElement.addItems(
			new DropDownItem(t("busyPolicy.app"), "app"),
			new DropDownItem(t("busyPolicy.skipWhenPlaying"), "skipWhenPlaying"),
		);

		this.nameElement.value = this.loadedGroup.name;
		this.modeElement.selectItemWithValue(this.loadedGroup.mode);
		this.busyPolicyElement.selectItemWithValue(this.loadedGroup.busyPolicy);
		this.volumeElement.value = this.loadedGroup.volume;
		this.keysElement.keys = this.loadedGroup.keys;

		this.removeButton.style.display = this.isInLinkedSoundboard ? "none" : "";
		this.okButton.textContent = t("common.save");
	}

	private async resolveKeysRecorded(previousKeys: number[]): Promise<void> {
		if (!this.loadedGroup) return;
		this.resolvingConflict = true;
		try {
			await HotkeyConflictModal.checkDraft(this.keysElement, { kind: "playable", uuid: this.loadedGroup.uuid }, previousKeys);
		} finally {
			this.resolvingConflict = false;
		}
	}

	private async validate(): Promise<boolean> {
		let valid = true;
		if (!this.nameElement.value || !this.nameElement.value.trim()) {
			this.nameElement.warn();
			valid = false;
		}

		return valid;
	}

	private async save(): Promise<void> {
		if (this.resolvingConflict || this.keysElement.isRecording) return;
		if (!this.loadedGroup) throw Error("Calling openForEdit is required.");
		if (!await this.validate()) return;

		this.loadedGroup.name = this.nameElement.value;
		this.loadedGroup.mode = this.modeElement.selectedItem?.value as GroupMode;
		this.loadedGroup.busyPolicy = this.busyPolicyElement.selectedItem?.value as GroupBusyPolicy;
		this.loadedGroup.volume = this.volumeElement.value;
		this.loadedGroup.keys = this.keysElement.keys;

		try {
			await window.actions.editPlayable(this.loadedGroup);
		} catch (error) {
			void new MessageModal(t("errors.library.saveFailed"), presentCommandError(error, t("errors.library.saveFailed")), true).open();
			return;
		}

		this.close();
	}

	private async removeGroup(): Promise<void> {
		if (!this.loadedGroup) throw Error("Calling openForEdit is required.");
		this.confirmingDeletion = true;
		let confirmed: boolean;
		try {
			confirmed = await confirmGroupDeletion(this.loadedGroup);
		} finally {
			this.confirmingDeletion = false;
		}
		// Cancelled: leave the editor and the data unchanged.
		if (!confirmed) return;
		try {
			await window.actions.deletePlayable(this.loadedGroup.uuid);
		} catch (error) {
			void new MessageModal(t("errors.library.saveFailed"), presentCommandError(error, t("errors.library.saveFailed")), true).open();
			return;
		}
		this.close();
	}

	private async ungroup(): Promise<void> {
		if (!this.loadedGroup) throw Error("Calling openForEdit is required.");
		this.confirmingDeletion = true;
		let confirmed: boolean;
		try {
			confirmed = await confirmGroupUngroup(this.loadedGroup);
		} finally {
			this.confirmingDeletion = false;
		}
		if (!confirmed) return;
		try {
			await window.actions.ungroupGroup(this.loadedGroup.uuid);
		} catch (error) {
			void new MessageModal(t("errors.library.saveFailed"), presentCommandError(error, t("errors.library.saveFailed")), true).open();
			return;
		}
		this.close();
	}
}
