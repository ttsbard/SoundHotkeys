import { t } from "../../i18n";
import { describeCommandError, presentCommandError } from "../../ipc/commandError";

/** A command nobody waits for. When it is refused there is nothing to undo, the interface
 * follows the events the backend sends, but the user is told: the move, the copy or the rename
 * did not happen. */
export function fireCommand(command: Promise<void>): void {
	void command.catch(error => {
		console.warn(describeCommandError(error));
		// Loaded here, not at the top: the dialogs import the elements that fire commands.
		const fallback = t("errors.ipc.unknown");
		void import("../modals").then(({ MessageModal }) => new MessageModal(t("common.error"), presentCommandError(error, fallback), true).open());
	});
}
