import { plural, t } from "../../i18n";
import { presentCommandError } from "../../ipc/commandError";
import { IImportCleanupFailure, ISoundData } from "../../shared/models/dataInterfaces";
import { InfoBalloon, Toggler } from "../elements";
import { MessageModal, Modal } from "../modals";
import showSourceCleanupFailures from "./sourceCleanupNotice";
import ImportAttempt from "../util/importAttempt";

export default class MultiSoundModal extends Modal {
	private moveToggler!: Toggler;
	private _isSaved = false;
	private pendingSaveRetry = false;
	private importAttempt = new ImportAttempt();

	private sounds?: ISoundData[];
	private parentUuid: string | null = null;
	private startIndex?: number;

	constructor() { super(false); }

	public get isSaved(): boolean { return this._isSaved; }

	public async openForAdd(paths: string[], parentUuid: string | null, startIndex?: number): Promise<string | null> {
		const soundData = await window.actions.getSoundDataFromPaths(paths);
		this.sounds = soundData;
		this.parentUuid = parentUuid;
		this.startIndex = startIndex;

		this.modalTitle = plural("sounds.adding", soundData.length);
		await super.open();
		return this.isSaved ? this.parentUuid : null; // This is set on save.
	}

	protected canCloseWithKey(): boolean {
		return true;
	}

	getContent(): HTMLElement[] {
		this.moveToggler = new Toggler(t("sounds.move"), new InfoBalloon(t("sound.move.info"), "top"));
		return [this.moveToggler];
	}

	getFooterButtons(): HTMLButtonElement[] {
		return [
			Modal.getButton(t("common.close"), () => { this.close(); }),
			Modal.getButton(t("common.add"), () => { void this.save(); })
		];
	}

	private async save(): Promise<void> {
		if (!this.sounds) throw Error("Calling openForAdd is required.");
		let cleanupFailures: IImportCleanupFailure[] | undefined;
		try {
			if (this.pendingSaveRetry) {
				await window.actions.saveSoundboards();
				this.pendingSaveRetry = false;
			} else {
				const operationId = this.importAttempt.for([this.sounds, this.parentUuid, this.moveToggler.isOn, this.startIndex]);
				const result = await window.actions.addSounds(
					this.sounds, this.parentUuid, this.moveToggler.isOn, this.startIndex, operationId);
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
		this._isSaved = true;
		this.close();
		if (cleanupFailures?.length) showSourceCleanupFailures(cleanupFailures);
	}
}
