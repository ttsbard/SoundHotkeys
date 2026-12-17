import { t } from "../../i18n";
import { Modal } from "../modals";

/** Modal asking a yes/no question: resolves true only when the confirm button is used,
 * while cancel, Escape and the dimmer resolve false. */
export default class ConfirmModal extends Modal {

	constructor(
		public readonly title: string,
		public readonly text: string | Node,
		public readonly confirmLabel: string,
		public readonly isDestructive = true,
	) {
		super(false);
		this.modalTitle = title;
	}

	/** Opens the modal and resolves with the user's choice. */
	public ask(): Promise<boolean> {
		return new Promise<boolean>(resolve => {
			let settled = false;
			const settle = (result: boolean): void => {
				if (settled) return;
				settled = true;
				this.close();
				resolve(result);
			};

			// Escape and the dimmer close the modal without a choice: treat as cancel.
			this.addEventListener("close", () => settle(false), { once: true });

			this.cancelButton = Modal.getButton(t("common.cancel"), () => settle(false));
			this.confirmButton = Modal.getButton(this.confirmLabel, () => settle(true), false, this.isDestructive);

			void this.open();
		});
	}

	private cancelButton!: HTMLButtonElement;
	private confirmButton!: HTMLButtonElement;

	protected canCloseWithKey(): boolean {
		return true;
	}

	protected getContent(): HTMLElement[] {
		const p = document.createElement("p");
		if (typeof this.text === "string") p.textContent = this.text;
		else p.append(this.text);
		return [p];
	}

	protected getFooterButtons(): HTMLButtonElement[] {
		return [this.cancelButton, this.confirmButton];
	}
}
