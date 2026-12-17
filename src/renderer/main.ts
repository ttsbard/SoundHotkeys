/** The entry of the page (`index.html`). */

import { boot } from "./boot";
import { t } from "../i18n";
import { describeCommandError } from "../ipc/commandError";

boot().catch(reportStartupFailure);

/** The window must not stay blank without a word: what can be shown by then is shown. */
async function reportStartupFailure(error: unknown): Promise<void> {
	console.error("The interface could not start.", describeCommandError(error));
	try {
		const { MessageModal } = await import("./modals");
		void new MessageModal(t("errors.startup.failed"), describeCommandError(error), true).open();
	} catch {
		// Nothing could be bound for the message: the console has it.
	}
}
