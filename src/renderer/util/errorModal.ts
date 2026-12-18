type ErrorModalOpener = (title: string, text: string) => void;

let openErrorModal: ErrorModalOpener | null = null;

/** Registers the handler that opens an error dialog once the modal definitions are loaded. */
export function registerErrorModal(opener: ErrorModalOpener): void {
	openErrorModal = opener;
}

/** Shows an error dialog when the modal definitions are loaded; returns whether one was opened. */
export function showErrorModal(title: string, text: string): boolean {
	if (!openErrorModal) return false;
	openErrorModal(title, text);
	return true;
}
