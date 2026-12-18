import { t } from "../../i18n";
import Keys from "../../shared/keys";
import Modal from "./modal";
import type { HotkeyOwner } from "../util/hotkeyConflicts";

export type HotkeyConflictChoice = "keep" | "reassign" | "cancel";

/** The dialog over a recording that is taken already: what else holds the combination, and
 * what becomes of those bindings. "Keep both" leaves them; "Reassign" gives the form the
 * order to clear them when it saves; "Cancel" gives the recording up, and the form puts the
 * combination the field held before back. Escape, the dimmer and closing answer "Cancel". */
export default class HotkeyConflictModal extends Modal {

	constructor(
		private readonly keys: number[],
		private readonly owners: readonly HotkeyOwner[],
	) {
		super(false);
		this.modalTitle = t("hotkeyConflict.title");
	}

	/** Opens the dialog and resolves with the user's choice. */
	public ask(): Promise<HotkeyConflictChoice> {
		return new Promise(resolve => {
			let settled = false;
			const settle = (choice: HotkeyConflictChoice): void => {
				if (settled) return;
				settled = true;
				this.close();
				resolve(choice);
			};

			this.addEventListener("close", () => settle("cancel"), { once: true });

			this.keepButton = Modal.getButton(t("hotkeyConflict.keepBoth"), () => settle("keep"));
			this.reassignButton = Modal.getButton(t("hotkeyConflict.reassign"), () => settle("reassign"));
			this.cancelButton = Modal.getButton(t("hotkeyConflict.cancel"), () => settle("cancel"));

			void this.open();
		});
	}

	private keepButton!: HTMLButtonElement;
	private reassignButton!: HTMLButtonElement;
	private cancelButton!: HTMLButtonElement;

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
		return [this.cancelButton, this.reassignButton, this.keepButton];
	}
}
