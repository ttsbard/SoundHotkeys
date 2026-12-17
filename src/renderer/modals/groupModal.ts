import { t } from "../../i18n";
import { presentCommandError } from "../../ipc/commandError";
import { GroupBusyPolicy, GroupMode, IGroupData } from "../../shared/models/dataInterfaces";
import { Dropdown, KeyRecorder, Slider, TextField } from "../elements";
import { DropDownItem } from "../elements/dropdown";
import { MessageModal, Modal } from "../modals";
import { confirmGroupDeletion } from "../util/groupDeletion";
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
		return !this.keysElement.isRecording && !this.confirmingDeletion;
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

		return [
			this.nameElement,
			this.modeElement,
			this.busyPolicyElement,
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
			Modal.getButton(t("common.close"), () => { this.close(); }, false, false),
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

	private async validate(): Promise<boolean> {
		let valid = true;
		if (!this.nameElement.value || !this.nameElement.value.trim()) {
			this.nameElement.warn();
			valid = false;
		}

		return valid;
	}

	private async save(): Promise<void> {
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
		try {
			await window.actions.ungroupGroup(this.loadedGroup.uuid);
		} catch (error) {
			void new MessageModal(t("errors.library.saveFailed"), presentCommandError(error, t("errors.library.saveFailed")), true).open();
			return;
		}
		this.close();
	}
}
