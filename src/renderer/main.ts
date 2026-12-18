/** The entry of the page (`index.html`). */

import { boot } from "./boot";
import { t } from "../i18n";
import { describeCommandError } from "../ipc/commandError";
import { showErrorModal } from "./util/errorModal";

boot().catch(reportStartupFailure);

/** The window must not stay blank without a word: what can be shown by then is shown. */
function reportStartupFailure(error: unknown): void {
	const message = describeCommandError(error);
	console.error("The interface could not start.", message);
	const title = t("errors.startup.failed");
	if (showErrorModal(title, message)) return;
	showFallbackStartupError(title, message);
}

/** Shown when `boot()` fails before `index.ts` (and the custom-element modals) has loaded. */
function showFallbackStartupError(title: string, message: string): void {
	try {
		const root = document.createElement("div");
		root.className = "modal error";

		const windowEl = document.createElement("div");
		windowEl.className = "modal-window";

		const dimmer = document.createElement("div");
		dimmer.className = "modal-dimmer";
		dimmer.addEventListener("click", () => root.remove());

		const header = document.createElement("div");
		header.className = "modal-header";
		const heading = document.createElement("h1");
		heading.textContent = title;
		header.append(heading);

		const body = document.createElement("div");
		body.className = "modal-body";
		const text = document.createElement("p");
		text.textContent = message;
		body.append(text);

		const footer = document.createElement("div");
		footer.className = "modal-footer";
		const okButton = document.createElement("button");
		okButton.textContent = t("common.ok");
		okButton.addEventListener("click", () => root.remove());
		footer.append(okButton);

		windowEl.append(header, body, footer);
		root.append(windowEl, dimmer);
		(document.body ?? document.documentElement).append(root);
	} catch {
		// Nothing could be bound for the message: the console has it.
	}
}
