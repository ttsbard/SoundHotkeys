import { getLocale, t, type MessageKey } from "../../i18n";
import {
	parseUpdateInstallProgress,
	updateInstallErrorLocaleKey,
	updateInstallStageLocaleKey,
	type UpdateInstallProgressDto,
	type UpdateInstallStage,
} from "../../shared/updates";
import Modal from "./modal";

/** What a start of the pipeline hands the dialog: the stage it answers with, or the command
 * rejection that never let it run. */
export interface UpdateInstallStart {
	progress?: UpdateInstallProgressDto,
	startError?: unknown,
}

/**
 * The progress of the in-app update installation
 * (`docs/roadmaps/09-updates.md`, stage 3).
 *
 * The pipeline runs detached in the backend: its stages arrive as
 * `updateInstallProgress` events, and this dialog only shows them. Closing the
 * window during the download cancels it — the same the «Cancel» button does —
 * but once the download finished and the signature was verified the pipeline is
 * committed: the dialog loses its buttons and the application exits into the
 * installer. A failed download or signature keeps the application running, and
 * the dialog offers a retry.
 */
export default class UpdateInstallModal extends Modal {
	private stage: UpdateInstallStage | null = null;
	private version: string | null = null;
	private downloaded = 0;
	private total: number | null = null;
	private errorText: string | null = null;
	private readonly startError: unknown;

	private barElement!: HTMLDivElement;
	private barFillElement!: HTMLDivElement;
	private stageElement!: HTMLParagraphElement;
	private statsElement!: HTMLDivElement;
	private errorElement!: HTMLDivElement;

	private readonly handleProgress = (payload: unknown): void => {
		const progress = parseUpdateInstallProgress(payload);
		if (!progress) {
			console.warn("The install progress event was not of the wire shape.");
			return;
		}
		this.applyProgress(progress);
	};

	constructor(start: UpdateInstallStart = {}) {
		super(false);
		this.startError = start.startError;
		if (start.progress) this.takeProgress(start.progress);
		if (this.stage === null) this.stage = "checking";
	}

	protected canCloseWithKey(): boolean {
		// Escape cancels a download, dismisses a failure, and does nothing once
		// the pipeline is committed: the application is on its way out.
		if (this.stage === "failed") return true;
		if (this.canCancel()) {
			void this.cancel();
			return false;
		}
		return false;
	}

	protected connectedCallback(): void {
		super.connectedCallback();
		window.events.updateInstallProgress.addHandler(this.handleProgress);
		this.updateView();
		if (this.startError !== undefined) this.fail(this.startError);
	}

	protected disconnectedCallback(): void {
		super.disconnectedCallback();
		window.events.updateInstallProgress.removeHandler(this.handleProgress);
	}

	getContent(): HTMLElement[] {
		const body = document.createElement("div");
		body.classList.add("update-install-body");

		this.barElement = document.createElement("div");
		this.barElement.classList.add("update-install-progress");
		this.barFillElement = document.createElement("div");
		this.barFillElement.classList.add("update-install-bar");
		this.barElement.append(this.barFillElement);

		this.stageElement = document.createElement("p");
		this.stageElement.classList.add("update-install-stage");

		this.statsElement = document.createElement("div");
		this.statsElement.classList.add("update-install-stats");

		this.errorElement = document.createElement("div");
		this.errorElement.classList.add("update-install-error");
		this.errorElement.setAttribute("role", "alert");

		body.append(this.barElement, this.stageElement, this.statsElement, this.errorElement);
		return [body];
	}

	getFooterButtons(): HTMLButtonElement[] {
		if (this.stage === "failed") {
			return [
				Modal.getButton(t("common.close"), () => { this.close(); }),
				Modal.getButton(t("about.updates.install.retry"), () => { void this.retry(); }, false, false),
			];
		}
		if (this.canCancel()) {
			return [Modal.getButton(t("common.cancel"), () => { void this.cancel(); })];
		}
		// Committed: nothing is asked of the user, and the application exits into the installer.
		return [];
	}

	//#region The stages

	/** A download can still be given up: before it finished and its signature was verified. */
	private canCancel(): boolean {
		return this.stage === "checking" || this.stage === "downloading";
	}

	private takeProgress(progress: UpdateInstallProgressDto): void {
		if (progress.stage === "cancelled") {
			// Given up: the dialog goes away with it.
			this.stage = null;
			this.close();
			return;
		}
		this.stage = progress.stage;
		if (progress.version) this.version = progress.version;
		this.downloaded = progress.downloaded;
		this.total = progress.total;
		this.errorText = progress.stage === "failed"
			? t(updateInstallErrorLocaleKey(progress.errorCode) as MessageKey)
			: null;
	}

	/** Takes one progress event in: a malformed one is dropped by the guard before it comes
	 * here, so the dialog never shows a stage the wire does not name. */
	private applyProgress(progress: UpdateInstallProgressDto): void {
		this.takeProgress(progress);
		this.updateView();
	}

	/** A start that did not run: said with the stable code the rejection carried. */
	private fail(error: unknown): void {
		this.stage = "failed";
		this.errorText = t(updateInstallErrorLocaleKey(startErrorCodeOf(error)) as MessageKey);
		this.updateView();
	}

	/** Takes the pipeline up again from its first stage. */
	private async retry(): Promise<void> {
		this.stage = "checking";
		this.errorText = null;
		this.updateView();
		try {
			this.applyProgress(await window.actions.updatesInstallStart());
		} catch (error) {
			this.fail(error);
		}
	}

	/** Gives the download up: the backend answers with the `cancelled` progress, or with
	 * `null` when the pipeline moved past the download already. */
	private async cancel(): Promise<void> {
		const cancelled = await window.actions.updatesInstallCancel().catch(() => null);
		if (cancelled) this.applyProgress(cancelled);
	}

	//#endregion

	//#region The view

	private updateView(): void {
		this.modalTitle = t("about.updates.install.title", { version: this.version ?? "" });
		const failed = this.stage === "failed";

		// The bar: the width while the download has a size to it, an indeterminate run
		// otherwise; nothing of it once the failure is shown.
		this.barElement.hidden = failed;
		this.barElement.setAttribute("aria-label", this.stageText());
		if (this.percent() !== null) {
			this.barFillElement.classList.remove("indeterminate");
			this.barFillElement.style.width = `${this.percent()}%`;
		} else {
			this.barFillElement.classList.add("indeterminate");
			this.barFillElement.style.width = "";
		}

		this.stageElement.textContent = failed ? "" : this.stageText();
		this.stageElement.hidden = failed;

		const stats = this.stage === "downloading" && this.total !== null && this.total > 0;
		this.statsElement.hidden = !stats;
		if (stats) {
			this.statsElement.replaceChildren(
				textOf(t("about.updates.install.size", {
					done: formatUpdateBytes(this.downloaded),
					total: formatUpdateBytes(this.total!),
				})),
				textOf(`${this.percent()}%`),
			);
		}

		this.errorElement.textContent = this.errorText ?? "";
		this.errorElement.hidden = !failed;

		this.querySelector(".modal-footer")?.replaceChildren(...this.getFooterButtons());
	}

	private stageText(): string {
		if (this.stage === null) return "";
		return this.stage === "launching"
			? t("about.updates.install.wait")
			: t(updateInstallStageLocaleKey(this.stage) as MessageKey);
	}

	/** 0..100 while the download has a size to it, `null` otherwise. */
	private percent(): number | null {
		if (this.stage !== "downloading" || this.total === null || this.total <= 0) return null;
		return Math.min(100, Math.round((this.downloaded / this.total) * 100));
	}

	//#endregion
}

/** The stable code of a rejected start: the prefix the command envelope carries is taken off,
 * so the locale key it maps to is the code the backend sent. */
function startErrorCodeOf(error: unknown): string | null {
	if (typeof error === "string") return error;
	if (typeof error === "object" && error !== null && "code" in error) {
		const code = (error as { code: unknown }).code;
		if (typeof code === "string") {
			return code.startsWith("updates.") ? code.slice("updates.".length) : code;
		}
	}
	return null;
}

/** A text node, for the replaceChildren of a row of stats. */
function textOf(text: string): Text {
	return document.createTextNode(text);
}

/** A byte count as a download size is read: in KB and MB, in the language of the interface. */
function formatUpdateBytes(bytes: number): string {
	const format = (value: number, digits: number): string =>
		new Intl.NumberFormat(getLocale(), { maximumFractionDigits: digits }).format(value);
	if (bytes < 1024) return `${bytes} B`;
	const mb = bytes / (1024 * 1024);
	if (mb >= 1) return `${format(mb, 1)} MB`;
	return `${format(bytes / 1024, 0)} KB`;
}
