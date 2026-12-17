import { t } from "../../i18n";
import { Modal } from "../modals";

export default class NewsModal extends Modal {
	private content!: string;

	constructor() {
		super(false);
		this.modalTitle = t("news.title");
	}

	/** Async factory method */
	static async load(): Promise<NewsModal> {
		const modal = new NewsModal();
		modal.content = await window.actions.getNewsHtml();
		return modal;
	}

	protected canCloseWithKey(): boolean {
		return true;
	}

	getContent(): HTMLElement[] {
		const d = document.createElement("div");
		d.classList.add("news");
		// The news are the backend's own static page, in the language of the interface: the
		// one place where markup from the backend is shown as markup.
		d.innerHTML = this.content;
		return [d];
	}

	getFooterButtons(): HTMLButtonElement[] {
		return [
			Modal.getButton(t("common.close"), () => { this.close(); }),
		];
	}
}
