import { Modal } from "./modals";

export default class ModalManager {
	private modalHolder: HTMLDivElement;
	private openModalCount = 0;

	constructor() {
		this.modalHolder = document.createElement("div");
		// The script is a module: it runs once the body is parsed, so the holder can go in
		// right away. (Waiting for `load` kept modals out of a document that never fires it.)
		(document.body ?? document.documentElement).append(this.modalHolder);
	}

	get hasOpenModal(): boolean { return this.openModalCount > 0; }

	openModal(modal: Modal): void {
		this.modalHolder.append(modal);
		this.openModalCount++;
	}

	closeModal(modal: Modal): void {
		modal.remove();
		this.openModalCount--;
	}
}
