/**
 * The bubble that says a new version is out, under the title bar
 * (`docs/roadmaps/09-updates.md`, stage 3).
 *
 * The backend pushes the whole update state after every check (`updateStatusChanged`), so a
 * check made in the tray shows here the same way. «Details» opens the About dialog, where the
 * release and its notes are; «×» hides the bubble for this version and says so to the backend
 * (`updatesDismiss`), so it stays hidden across checks and restarts until a newer version is
 * out. The release the card of the About dialog shows is not the bubble's to hide: the
 * dismissal hides the bubble alone.
 */

import { bindLanguage, t } from "../i18n";
import { panelReleaseOf, type ReleaseInfoDto, type UpdateStatusDto } from "../shared/updates";

/** Binds the bubble to the events of the backend. Called once, when the window starts. */
export function setupUpdateBubble(): void {
	const bubble = document.getElementById("update-bubble");
	const textElement = document.getElementById("update-bubble-text");
	const detailsButton = document.getElementById("update-bubble-details");
	const closeButton = document.getElementById("update-bubble-close");
	// The bubble is of the shell (`index.html`): a window without it has nothing to say here.
	if (!bubble || !textElement || !detailsButton || !closeButton) return;

	/** The state as the backend last told it. */
	let status: UpdateStatusDto | null = null;
	/** The release the bubble announces: strictly newer and not dismissed. */
	let release: ReleaseInfoDto | null = null;

	function update(): void {
		release = panelReleaseOf(status);
		bubble!.hidden = release === null;
		textElement!.textContent = release === null ? "" : t("shell.updates.available", { version: release.version });
		detailsButton!.textContent = t("shell.updates.details");
		closeButton!.title = t("shell.updates.close");
		closeButton!.setAttribute("aria-label", t("shell.updates.close"));
	}

	detailsButton.addEventListener("click", () => {
		// Loaded as it is opened: the dialogs of the shell are not kept in the page.
		void import("./modals").then(({ MSModal }) => void new MSModal().open());
	});
	closeButton.addEventListener("click", () => {
		const version = release?.version;
		// Hidden at once: the answer of the backend says the same, later.
		bubble.hidden = true;
		if (version) void window.actions.updatesDismiss(version).catch(console.warn);
	});

	window.events.updateStatusChanged.addHandler(snapshot => {
		status = snapshot;
		update();
	});
	// What is known at startup, and the language the bubble speaks.
	void window.actions.updatesGetStatus()
		.then(snapshot => {
			status = snapshot;
			update();
		})
		.catch(console.warn);
	bindLanguage(update);
}
