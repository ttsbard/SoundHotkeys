import { t } from "../../i18n";
import { describeCommandError, presentCommandError } from "../../ipc/commandError";
import { showErrorModal } from "./errorModal";

/** A command nobody waits for. When it is refused there is nothing to undo, the interface
 * follows the events the backend sends, but the user is told: the move, the copy or the rename
 * did not happen. */
export function fireCommand(command: Promise<void>): void {
	void command.catch(error => {
		console.warn(describeCommandError(error));
		const fallback = t("errors.ipc.unknown");
		showErrorModal(t("common.error"), presentCommandError(error, fallback));
	});
}
