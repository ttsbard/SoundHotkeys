import { getLocale, t, type MessageKey } from "../../i18n";
import { presentCommandError } from "../../ipc/commandError";
import type {
	SoundsTransferPhase,
	SoundsTransferPrepareInfo,
	SoundsTransferProgressDto,
	SoundsTransferResult,
} from "../../shared/models/dataInterfaces";
import Modal from "./modal";

/**
 * The dialog that moves the sounds to another folder, or back to the standard one
 * (`docs/roadmaps/10-folders.md`, after `DataTransferModal.vue` of `app-tts-v2`).
 *
 * The backend does the moving: the dialog prepares it (`prepareSoundsTransfer`), asks for
 * it (`confirm` of the stage of the same name), and shows the progress that arrives as
 * `soundsTransferProgress` events under the operation id of the attempt. While the copying
 * goes on, nothing closes the dialog — Escape, a button or the background alike — for the
 * window that goes away in the middle of it would leave the move without its reader.
 *
 * Nothing is deleted from the old folder until the copy is whole and the profile is saved,
 * so a failure of it is said with the ways to try again or to leave everything as it was.
 */
export default class SoundsTransferModal extends Modal {
	private stage: "preparing" | "confirm" | "transferring" | "error" | "success" = "preparing";
	/** Where the sounds would go: the folder picked in the settings, or `null` for the
	 * standard one, which a reset asks for. */
	private readonly target: string | null;
	private sourcePath = "";
	private targetPath = "";
	private totalBytes = 0;
	private completedBytes = 0;
	private phase: SoundsTransferPhase = "preparing";
	private errorText: string | null = null;
	private result: SoundsTransferResult | null = null;
	/** The attempt the progress events belong to, and whether its start was asked for
	 * already: a second press of «Transfer» starts nothing twice. */
	private operationId: string | null = null;
	private confirmStarted = false;

	private summaryElement!: HTMLDivElement;
	private barElement!: HTMLDivElement;
	private barFillElement!: HTMLDivElement;
	private phaseElement!: HTMLParagraphElement;
	private statsElement!: HTMLDivElement;
	private waitElement!: HTMLParagraphElement;
	private errorElement!: HTMLDivElement;

	/** One event of the copying, of the attempt this dialog started: where it is now, and
	 * what is left. An event of another attempt — none can run, but one that was closed
	 * with the dialog could still be said — is dropped. */
	private readonly handleProgress = (payload: SoundsTransferProgressDto): void => {
		if (payload.operationId !== this.operationId || this.stage !== "transferring") return;
		this.phase = phaseOf(payload.phase);
		this.completedBytes = typeof payload.completedBytes === "number" ? payload.completedBytes : 0;
		this.totalBytes = typeof payload.totalBytes === "number" ? payload.totalBytes : 0;
		this.updateView();
	};

	constructor(target: string | null) {
		super(false);
		this.target = target;
		this.modalTitle = t("soundsTransfer.title");
	}

	protected canCloseWithKey(): boolean {
		// Escape leaves the dialog alone while the sounds are being moved: there is nothing
		// to answer it with, and the window is not to go away in the middle of the move.
		return this.stage !== "transferring";
	}

	protected canCloseWithBackdrop(): boolean {
		return this.stage !== "transferring";
	}

	protected connectedCallback(): void {
		super.connectedCallback();
		window.events.soundsTransferProgress.addHandler(this.handleProgress);
		this.updateView();
		void this.startSession();
	}

	protected disconnectedCallback(): void {
		super.disconnectedCallback();
		window.events.soundsTransferProgress.removeHandler(this.handleProgress);
	}

	getContent(): HTMLElement[] {
		const body = document.createElement("div");
		body.classList.add("sounds-transfer-body");

		this.summaryElement = document.createElement("div");
		this.summaryElement.classList.add("sounds-transfer-summary");

		this.barElement = document.createElement("div");
		this.barElement.classList.add("sounds-transfer-progress");
		this.barFillElement = document.createElement("div");
		this.barFillElement.classList.add("sounds-transfer-bar");
		this.barElement.append(this.barFillElement);

		this.phaseElement = document.createElement("p");
		this.phaseElement.classList.add("sounds-transfer-phase");

		this.statsElement = document.createElement("div");
		this.statsElement.classList.add("sounds-transfer-stats");

		this.waitElement = document.createElement("p");
		this.waitElement.classList.add("sounds-transfer-wait");

		this.errorElement = document.createElement("div");
		this.errorElement.classList.add("sounds-transfer-error");
		this.errorElement.setAttribute("role", "alert");

		body.append(this.summaryElement, this.barElement, this.phaseElement, this.statsElement, this.waitElement, this.errorElement);
		return [body];
	}

	getFooterButtons(): HTMLButtonElement[] {
		switch (this.stage) {
			case "confirm":
				return [
					Modal.getButton(t("common.cancel"), () => { this.close(); }),
					Modal.getButton(t("soundsTransfer.transfer"), () => { void this.confirmTransfer(); }),
				];
			case "error":
				return [
					Modal.getButton(t("soundsTransfer.retry"), () => { void this.retry(); }),
					Modal.getButton(t("common.close"), () => { this.close(); }),
				];
			case "success":
				return [Modal.getButton(t("common.close"), () => { this.close(); })];
			case "transferring":
				// Nothing is asked of the user while the sounds are being moved, and nothing
				// closes the dialog either.
				return [];
			case "preparing":
				return [Modal.getButton(t("common.cancel"), () => { this.close(); })];
		}
	}

	//#region The stages

	/** The attempt from the start: what would move, where to, and how much of it. A check
	 * that fails is said, with the ways to try again or to leave it. */
	private async startSession(): Promise<void> {
		this.stage = "preparing";
		this.errorText = null;
		this.result = null;
		this.confirmStarted = false;
		this.operationId = null;
		this.completedBytes = 0;
		this.phase = "preparing";
		this.updateView();
		try {
			const info = await window.actions.prepareSoundsTransfer(this.target);
			this.takePrepare(info);
			this.stage = "confirm";
		} catch (error) {
			this.fail(error);
			return;
		}
		this.updateView();
	}

	private takePrepare(info: SoundsTransferPrepareInfo): void {
		this.sourcePath = typeof info.sourcePath === "string" ? info.sourcePath : "";
		this.targetPath = typeof info.targetPath === "string" ? info.targetPath : "";
		this.totalBytes = typeof info.totalBytes === "number" && info.totalBytes > 0 ? info.totalBytes : 0;
	}

	/** The move confirmed: the backend copies, and says how far it is. The answer of the
	 * command comes when everything is copied, saved, and cleaned out after itself. */
	private async confirmTransfer(): Promise<void> {
		if (this.stage !== "confirm" || this.confirmStarted) return;
		this.confirmStarted = true;
		this.operationId = newOperationId();
		this.phase = "preparing";
		this.completedBytes = 0;
		this.errorText = null;
		this.stage = "transferring";
		this.updateView();
		try {
			this.result = await window.actions.transferSounds(this.target, this.operationId);
			this.operationId = null;
			this.stage = "success";
		} catch (error) {
			this.operationId = null;
			this.fail(error);
			return;
		}
		this.updateView();
	}

	/** What went wrong, said with the code the command carried: the text of the backend is
	 * for the logs. */
	private fail(error: unknown): void {
		this.errorText = presentCommandError(error, t("soundsTransfer.error"));
		this.stage = "error";
		this.updateView();
	}

	/** Takes the move up again from its first stage: the check is made anew, for the folders
	 * may have changed since the attempt that failed. */
	private async retry(): Promise<void> {
		if (this.stage !== "error") return;
		await this.startSession();
	}

	//#endregion

	//#region The view

	private updateView(): void {
		this.modalTitle = t("soundsTransfer.title");
		const transferring = this.stage === "transferring";

		// The summary: what would move where, while it is being asked about; where it went,
		// while it is being moved; and where it is now, once it is. Nothing of it while the
		// folders are being read, or after a failure.
		this.summaryElement.replaceChildren(...this.summary());
		this.summaryElement.hidden = this.stage === "preparing" || this.stage === "error";

		// The bar: a run without a size to it while the folders are being read or finished
		// with, the share of what is copied otherwise; nothing of it once it is asked about,
		// said about, or failed.
		this.barElement.hidden = this.stage !== "preparing" && this.stage !== "transferring";
		this.barElement.setAttribute("aria-label", this.phaseText());
		const percent = this.percent();
		if (transferring && percent !== null) {
			this.barFillElement.classList.remove("indeterminate");
			this.barFillElement.style.width = `${percent}%`;
		} else {
			this.barFillElement.classList.add("indeterminate");
			this.barFillElement.style.width = "";
		}

		this.phaseElement.textContent = this.stage === "confirm" || this.stage === "success" || this.stage === "error"
			? "" : this.phaseText();
		this.phaseElement.hidden = this.phaseElement.textContent === "";

		const withStats = transferring && this.totalBytes > 0;
		this.statsElement.hidden = !withStats;
		if (withStats) {
			this.statsElement.replaceChildren(
				textOf(t("soundsTransfer.transferred", {
					done: formatBytes(this.completedBytes),
					total: formatBytes(this.totalBytes),
				})),
				textOf(`${this.percent() ?? 0}%`),
			);
		}

		this.waitElement.textContent = transferring ? t("soundsTransfer.wait") : "";
		this.waitElement.hidden = !transferring;

		this.errorElement.textContent = this.errorText ?? "";
		this.errorElement.hidden = this.stage !== "error";

		this.querySelector(".modal-footer")?.replaceChildren(...this.getFooterButtons());
	}

	/** The paths and the size of the stage, as the stage names them. */
	private summary(): HTMLElement[] {
		if (this.stage === "success" && this.result) {
			return [
				line(t("soundsTransfer.success")),
				path(this.result.path),
			];
		}
		if (this.stage === "transferring") {
			return [
				line(t("soundsTransfer.toTarget")),
				path(this.targetPath),
			];
		}
		if (this.stage === "confirm") {
			return [
				line(t("soundsTransfer.toTarget")),
				path(this.targetPath),
				line(t("soundsTransfer.fromSource")),
				path(this.sourcePath),
				line(t("soundsTransfer.totalSize", { total: formatBytes(this.totalBytes) }), "sounds-transfer-size"),
			];
		}
		return [];
	}

	private phaseText(): string {
		if (this.stage === "preparing") return t("soundsTransfer.phase.preparing");
		if (this.stage === "transferring") return t(`soundsTransfer.phase.${this.phase}` as MessageKey);
		return "";
	}

	/** 0..100 while the copying has a size to it, `null` otherwise: what has no size is not
	 * said in percents. */
	private percent(): number | null {
		if (this.stage !== "transferring" || this.totalBytes <= 0) return null;
		return Math.min(100, Math.max(0, Math.round((this.completedBytes / this.totalBytes) * 100)));
	}

	//#endregion
}

/** A phase the wire named, or the preparing that stands in for what it did not. */
function phaseOf(raw: unknown): SoundsTransferPhase {
	return raw === "copying" || raw === "finalizing" ? raw : "preparing";
}

/** A name for the attempt, so that the events of it are its alone. */
function newOperationId(): string {
	if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
		return `transfer-${crypto.randomUUID()}`;
	}
	return `transfer-${Date.now()}-${Math.random().toString(36).slice(2)}`;
}

/** A byte count as the size of a folder is read, in the language of the interface. */
function formatBytes(bytes: number): string {
	const value = Number.isFinite(bytes) && bytes > 0 ? bytes : 0;
	const units = getLocale() === "ru" ? ["Б", "КБ", "МБ", "ГБ", "ТБ"] : ["B", "KB", "MB", "GB", "TB"];
	const index = value === 0 ? 0 : Math.min(units.length - 1, Math.floor(Math.log(value) / Math.log(1024)));
	return `${(value / 1024 ** index).toLocaleString(getLocale(), { maximumFractionDigits: 2 })} ${units[index]}`;
}

/** A whole phrase of the summary: never a translated name combined with a translated prefix. */
function line(text: string, className = "sounds-transfer-line"): HTMLParagraphElement {
	const element = document.createElement("p");
	element.classList.add(className);
	element.textContent = text;
	return element;
}

/** A path of its own line, broken anywhere rather than run out of the dialog. */
function path(text: string): HTMLParagraphElement {
	const element = document.createElement("p");
	element.classList.add("sounds-transfer-path");
	element.textContent = text;
	return element;
}

/** A text node, for the row of stats. */
function textOf(text: string): Text {
	return document.createTextNode(text);
}
