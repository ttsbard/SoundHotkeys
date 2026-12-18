import { t } from "../../i18n";
import iconUrl from "../../res/img/icon.svg";
import { Modal, NewsModal } from "../modals";

/** «О программе»: the name, the version and the description, the links and the check for
 * updates — and the short help of the application one press away, which is read without
 * the network. The dialog has two pages; each brings the buttons of its footer. */
export default class MSModal extends Modal {
	versionElement!: HTMLHeadingElement;
	updateButton!: HTMLButtonElement;
	updateInfoElement!: HTMLParagraphElement;

	/** The name of the application is not translated: the dialog is titled with it, and the
	 * help carries it in the translations themselves. */
	private readonly appName = "SoundHotkeys";
	private aboutView!: HTMLDivElement;
	private helpView!: HTMLDivElement;

	constructor() {
		super(false);
		this.modalTitle = this.appName;
	}

	protected canCloseWithKey(): boolean {
		return true;
	}

	getContent(): HTMLElement[] {
		this.aboutView = this.buildAboutView();
		this.helpView = this.buildHelpView();
		// The about page opens; the help is hidden until «How to use» is taken.
		this.helpView.classList.add("about-hidden");
		return [this.aboutView, this.helpView];
	}

	getFooterButtons(): HTMLButtonElement[] {
		return [this.closeButton()];
	}

	private buildAboutView(): HTMLDivElement {
		const view = document.createElement("div");
		view.classList.add("about-view");

		const icon = document.createElement("img");
		icon.src = iconUrl;
		icon.alt = this.appName;
		icon.classList.add("about-icon");

		const ver = document.createElement("h4");
		ver.classList.add("about-version");
		this.versionElement = ver;

		const description = document.createElement("p");
		description.classList.add("about-description");
		description.textContent = t("about.description");

		const buttons = document.createElement("div");
		buttons.classList.add("about-buttons");

		const btnGitHub = Modal.getIconButton("open_in_browser", t("about.github"), () => void window.actions.openRepo());
		const btnReport = Modal.getIconButton("open_in_browser", t("about.feedback"), () => void window.actions.openFeedback());

		const btnChanges = Modal.getButton(t("about.changes"), async (): Promise<void> => {
			this.close();
			if (!this.parentElement) return;
			const newsModal = await NewsModal.load();
			void newsModal.open();
		});

		this.updateInfoElement = document.createElement("p");
		this.updateInfoElement.classList.add("about-update-info");
		this.updateInfoElement.style.display = "none";

		const btnCheckUpdates = Modal.getButton(t("about.checkUpdates"), async (): Promise<void> => {
			await this.checkUpdate();
		});
		this.updateButton = btnCheckUpdates;

		const btnHelp = Modal.getButton(t("about.howToUse"), () => { this.showHelp(); });

		buttons.append(btnGitHub, btnReport, btnChanges, btnCheckUpdates, btnHelp);
		view.append(icon, ver, description, buttons, this.updateInfoElement);
		void this.setVersionNumber();

		return view;
	}

	private buildHelpView(): HTMLDivElement {
		const view = document.createElement("div");
		view.classList.add("about-help");
		// The topics are translations: text, never markup, so the help works offline.
		const topics = [
			["about.help.sounds.title", "about.help.sounds.text"],
			["about.help.hotkeys.title", "about.help.hotkeys.text"],
			["about.help.boards.title", "about.help.boards.text"],
			["about.help.audio.title", "about.help.audio.text"],
			["about.help.appearance.title", "about.help.appearance.text"],
		] as const;
		for (const [titleKey, textKey] of topics) {
			const section = document.createElement("section");
			section.classList.add("about-topic");
			const title = document.createElement("h5");
			title.textContent = t(titleKey);
			const text = document.createElement("p");
			text.textContent = t(textKey);
			section.append(title, text);
			view.append(section);
		}
		return view;
	}

	private showAbout(): void {
		this.modalTitle = this.appName;
		this.aboutView.classList.remove("about-hidden");
		this.helpView.classList.add("about-hidden");
		this.setFooterButtons([this.closeButton()]);
	}

	private showHelp(): void {
		this.modalTitle = t("about.helpTitle");
		this.aboutView.classList.add("about-hidden");
		this.helpView.classList.remove("about-hidden");
		this.setFooterButtons([
			Modal.getButton(t("about.back"), () => { this.showAbout(); }),
			this.closeButton(),
		]);
	}

	private closeButton(): HTMLButtonElement {
		return Modal.getButton(t("common.close"), () => { this.close(); });
	}

	/** The footer is built once when the dialog opens: a page of the dialog brings its own
	 * buttons in its place. */
	private setFooterButtons(buttons: HTMLButtonElement[]): void {
		this.querySelector(".modal-footer")?.replaceChildren(...buttons);
	}

	private async checkUpdate(): Promise<void> {
		this.updateInfoElement.textContent = t("about.checking");
		this.updateInfoElement.style.display = "";
		try {
			const state = await window.actions.checkUpdate();
			switch (state) {
				case "downloading":
					this.updateInfoElement.textContent = t("about.downloading");
					break;
				case "downloaded":
					this.showUpdateReady();
					break;
				case "upToDate":
					this.updateInfoElement.textContent = t("about.upToDate");
					break;
			}
		} catch {
			// Offline, or the check refused: it is said and the reading goes on.
			this.updateInfoElement.textContent = t("about.updateError");
		}
	}

	private async setVersionNumber(): Promise<void> {
		const version = await window.actions.getVersion();
		this.versionElement.textContent = t("about.version", { version });
	}

	private showUpdateReady(): void {
		this.updateInfoElement.textContent = t("about.restartToUpdate");
		this.updateButton.textContent = t("about.restart");
		// The check has become the restart: the update is downloaded already.
		this.updateButton.onclick = () => { window.actions.installUpdate(); };
	}
}
