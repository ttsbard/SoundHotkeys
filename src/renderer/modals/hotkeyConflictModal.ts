import { t } from "../../i18n";
import Keys from "../../shared/keys";
import type KeyRecorder from "../elements/keyRecorder";
import { presentCommandError } from "../../ipc/commandError";
import { showErrorModal } from "../util/errorModal";
import Modal from "./modal";
import { findHotkeyConflicts, type HotkeyExclusion, type HotkeyOwner } from "../util/hotkeyConflicts";

export default class HotkeyConflictModal extends Modal {

	/** A later edit or clear owns its field even if the lookup finishes out of order. */
	static async checkDraft(field: KeyRecorder, owner: HotkeyExclusion, previous: number[]): Promise<void> {
		const candidate = field.keys;
		try {
			const conflicts = await findHotkeyConflicts(candidate, owner);
			if (!field.isConnected || candidate !== field.keys || !conflicts.length) return;
			field.keys = previous;
			await new HotkeyConflictModal(candidate, conflicts).ask();
		} catch (error) {
			if (!field.isConnected || candidate !== field.keys) return;
			field.keys = previous;
			const fallback = t("errors.ipc.unknown");
			showErrorModal(fallback, presentCommandError(error, fallback));
		}
	}

	constructor(
		private readonly keys: number[],
		private readonly owners: readonly HotkeyOwner[],
	) {
		super(false);
		this.modalTitle = t("hotkeyConflict.title");
	}

	public ask(): Promise<void> {
		return new Promise(resolve => {
			this.addEventListener("close", () => resolve(), { once: true });
			void this.open();
		});
	}

	protected canCloseWithKey(): boolean {
		return true;
	}

	protected getContent(): HTMLElement[] {
		// Every conflict is one combination, the one that was recorded: it is said once, and
		// the rows name what holds it.
		const description = Modal.getText(t("hotkeyConflict.description", { keys: Keys.toKeyString(this.keys) }));

		const list = document.createElement("div");
		list.classList.add("hotkey-conflict-list");
		for (const owner of this.owners) {
			const row = document.createElement("div");
			row.classList.add("hotkey-conflict-row");
			const name = document.createElement("span");
			name.classList.add("hotkey-conflict-name");
			name.textContent = owner.name;
			row.append(name);
			// Where the binding sits: the soundboard that holds a playable, and the settings
			// for a quick action. A soundboard is a place of its own, and says nothing more.
			const where = owner.kind === "playable" ? owner.where : owner.kind === "quickAction" ? t("settings.title") : null;
			if (where !== null) {
				const place = document.createElement("span");
				place.classList.add("hotkey-conflict-where");
				place.textContent = where;
				row.append(place);
			}
			list.append(row);
		}

		return [description, list];
	}

	protected getFooterButtons(): HTMLButtonElement[] {
		return [Modal.getButton(t("common.ok"), () => this.close())];
	}
}
