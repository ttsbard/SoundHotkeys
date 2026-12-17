import { t } from "../../i18n";
import { Modal } from "../modals";

/** A dialog with a message: the title, and a text that is plain text or a node built in code
 * (a list, a paragraph with emphasis). */
export default class MessageModal extends Modal {

	constructor(
		public readonly title: string,
		public readonly text: string | Node,
		isError: boolean,
	) {
		super(isError);
		this.modalTitle = title;
	}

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
		return [
			Modal.getButton(t("common.ok"), () => void this.close()),
		];
	}
}
