import { getLocale, t } from "../../i18n";
import { presentCommandError } from "../../ipc/commandError";
import {
	UPDATE_CHECK_ERROR_LOCALE_KEY,
	upToDateFromStatus,
	type ReleaseInfoDto,
	type UpdateStatusDto,
} from "../../shared/updates";
import { Modal } from "../modals";
import UpdateInstallModal from "./updateInstallModal";

/** Version, the update checks, project links and offline help. */
export default class MSModal extends Modal {
	versionElement!: HTMLHeadingElement;

	/** The name of the application is not translated: the dialog is titled with it, and the
	 * help carries it in the translations themselves. */
	private readonly appName = "SoundHotkeys";
	private aboutView!: HTMLDivElement;
	/** The card of the update checks, rebuilt as the state it shows changes. */
	private updatesBlock!: HTMLDivElement;
	/** The state as the backend last told it. */
	private status: UpdateStatusDto | null = null;
	/** A check this dialog asked for is on its way: the backend says the same, later. */
	private checkingLocally = false;

	private readonly handleStatusChanged = (snapshot: UpdateStatusDto): void => {
		this.status = snapshot;
		this.checkingLocally = false;
		this.updateUpdatesCard();
	};

	constructor() {
		super(false);
		this.modalTitle = this.appName;
	}

	protected canCloseWithKey(): boolean {
		return true;
	}

	protected connectedCallback(): void {
		super.connectedCallback();
		// The checks of the backend — a scheduled one included — are heard while the dialog is
		// open: the card moves with them, and what a previous window learnt is read once here.
		window.events.updateStatusChanged.addHandler(this.handleStatusChanged);
		void window.actions.updatesGetStatus()
			.then(snapshot => {
				this.status = snapshot;
				this.updateUpdatesCard();
			})
			.catch(console.warn);
	}

	protected disconnectedCallback(): void {
		super.disconnectedCallback();
		window.events.updateStatusChanged.removeHandler(this.handleStatusChanged);
	}

	getContent(): HTMLElement[] {
		this.aboutView = this.buildAboutView();
		return [this.aboutView];
	}

	getFooterButtons(): HTMLButtonElement[] {
		return [this.closeButton()];
	}

	private buildAboutView(): HTMLDivElement {
		const view = document.createElement("div");
		view.classList.add("about-view");

		const ver = document.createElement("h4");
		ver.classList.add("about-version");
		this.versionElement = ver;

		// The card of the update checks: filled once the backend answers, and after every
		// check it hears of, while the dialog is open.
		this.updatesBlock = document.createElement("div");
		this.updatesBlock.classList.add("about-updates");

		const buttons = document.createElement("div");
		buttons.classList.add("about-buttons");

		const btnGitHub = Modal.getIconButton("open_in_browser", t("about.github"), () => void window.actions.openRepo());
		const btnReport = Modal.getIconButton("open_in_browser", t("about.feedback"), () => void window.actions.openFeedback());

		buttons.append(btnGitHub, btnReport);
		view.append(ver, buttons, this.updatesBlock);
		void this.setVersionNumber();

		return view;
	}

	private closeButton(): HTMLButtonElement {
		return Modal.getButton(t("common.close"), () => { this.close(); });
	}

	private async setVersionNumber(): Promise<void> {
		const version = await window.actions.getVersion();
		this.versionElement.textContent = t("about.version", { version });
	}

	//#region The update checks

	/** Whether a check is on its way: one this dialog asked for, or one of the backend's —
	 * a scheduled check moves the card the same way. */
	private isChecking(): boolean {
		return this.checkingLocally || this.status?.checking === true;
	}

	/** Asks for a check now: the button is out of use while it runs, and the card is rebuilt
	 * by the answer, or by the event the backend broadcasts anyway. */
	private async checkNow(): Promise<void> {
		if (this.isChecking()) return;
		this.checkingLocally = true;
		this.updateUpdatesCard();
		try {
			this.status = await window.actions.updatesCheckNow();
		} catch (error) {
			// The command itself did not run; what a failed check says, the card says too.
			console.warn(presentCommandError(error, t("about.updates.errors.generic")));
		} finally {
			this.checkingLocally = false;
			this.updateUpdatesCard();
		}
	}

	/** When the last check ran, or that none has yet. */
	private lastCheckText(): string {
		const at = this.status?.lastCheckAt ?? null;
		if (!at) return t("about.updates.lastCheck.never");
		const time = new Intl.DateTimeFormat(getLocale(), { dateStyle: "short", timeStyle: "short" })
			.format(new Date(at));
		return t("about.updates.lastCheck.at", { time });
	}

	/** The card as the state has it: when the last check ran, the button that runs one, and
	 * what came of it — the release, or the up-to-date line, or the calm plate of a failure.
	 * A found release is shown whatever the bubble's dismissal says: that one hides the
	 * bubble alone. */
	private updateUpdatesCard(): void {
		const block = this.updatesBlock;
		block.replaceChildren();

		const row = document.createElement("div");
		row.classList.add("about-updates-row");
		const lastCheck = document.createElement("span");
		lastCheck.classList.add("about-updates-lastcheck");
		lastCheck.textContent = this.lastCheckText();
		row.append(lastCheck, this.buildCheckButton());
		block.append(row);

		const snapshot = this.status;
		if (snapshot?.lastAttemptError) {
			block.append(this.plate(t(UPDATE_CHECK_ERROR_LOCALE_KEY), "about-updates-error"));
		} else if (upToDateFromStatus(snapshot)) {
			const ok = document.createElement("span");
			ok.classList.add("about-updates-ok");
			ok.textContent = t("about.updates.upToDate");
			block.append(ok);
		}
		const release = snapshot?.updateAvailable ? snapshot.latest : null;
		if (release) block.append(this.buildReleaseCard(release));
	}

	/** The button that runs a check: out of use while one runs, with its icon going round. */
	private buildCheckButton(): HTMLButtonElement {
		const busy = this.isChecking();
		const button = document.createElement("button");
		button.type = "button";
		button.classList.add("about-updates-check");
		button.disabled = busy;
		const label = document.createElement("span");
		label.textContent = busy ? t("about.updates.checking") : t("about.updates.checkNow");
		const icon = document.createElement("i");
		icon.textContent = busy ? "sync" : "refresh";
		if (busy) icon.classList.add("ui-spin");
		button.append(label, icon);
		button.onclick = () => { void this.checkNow(); };
		return button;
	}

	/** A calm plate of a line of text: what a failed check says, in place of an error. */
	private plate(text: string, className: string): HTMLDivElement {
		const element = document.createElement("div");
		element.classList.add("about-plate", className);
		element.setAttribute("role", "status");
		element.textContent = text;
		return element;
	}

	/** The card of the release that was found: its title, the page on GitHub, the notes as
	 * plain text, and the in-app installation when the build offers one. */
	private buildReleaseCard(release: ReleaseInfoDto): HTMLDivElement {
		const card = document.createElement("div");
		card.classList.add("about-release");

		const head = document.createElement("div");
		head.classList.add("about-release-head");
		const title = document.createElement("span");
		title.classList.add("about-release-title");
		title.textContent = t("about.updates.available", { version: release.version });
		const open = Modal.getIconButton("open_in_browser", t("about.updates.openRelease"), () => {
			void window.actions.openRelease(release.url).catch(console.warn);
		});
		head.append(title, open);

		const notes = document.createElement("div");
		notes.classList.add("about-release-notes");
		// The notes are plain text, cleaned by the backend: shown, never rendered.
		notes.textContent = release.notes;
		notes.tabIndex = 0;

		card.append(head, notes);
		if (this.status?.installAvailable) {
			const install = Modal.getButton(t("about.updates.install.label"), () => {
				void this.install();
			});
			install.classList.add("about-release-install");
			card.append(install);
		}
		return card;
	}

	/** Starts the in-app installation and opens the dialog of its progress. The pipeline runs
	 * detached: what the start answers is its first stage, the rest arrives as events — the
	 * dialog hears them itself. A start that did not run at all opens the dialog on its
	 * failure. */
	private async install(): Promise<void> {
		try {
			const progress = await window.actions.updatesInstallStart();
			void new UpdateInstallModal({ progress }).open();
		} catch (error) {
			void new UpdateInstallModal({ startError: error }).open();
		}
	}

	//#endregion
}
