import { t } from "../../i18n";
import iconUrl from "../../res/img/icon.svg";
import { Modal, NewsModal } from "../modals";

export default class MSModal extends Modal {
	versionElement!: HTMLHeadingElement;
	updateButton!: HTMLButtonElement;
	updateInfoElement!: HTMLParagraphElement;

	constructor() {
		super(false);
		// The name of the application is not translated.
		this.modalTitle = "SoundHotkeys";
	}

	protected canCloseWithKey(): boolean {
		return true;
	}

	getContent(): HTMLElement[] {
		const icon = document.createElement("img");
		icon.src = iconUrl;
		icon.alt = "SoundHotkeys";
		icon.style.display = "block";
		icon.style.margin = "auto";
		icon.style.marginBottom = "8px";
		icon.style.height = "64px";

		const ver = document.createElement("h4");
		ver.style.textAlign = "center";
		ver.style.marginBottom = "22px";
		this.versionElement = ver;

		const buttons = document.createElement("div");
		buttons.style.display = "grid";
		buttons.style.gap = "8px";
		buttons.style.gridTemplateColumns = "repeat(2, 130px)";
		buttons.style.justifyContent = "center";

		const btnGitHub = Modal.getIconButton("open_in_browser", t("about.github"), () => void window.actions.openRepo());
		btnGitHub.style.lineHeight = "1";

		const btnReport = Modal.getIconButton("open_in_browser", t("about.feedback"), () => void window.actions.openFeedback());
		btnReport.style.lineHeight = "1";

		const btnChanges = Modal.getButton(t("about.changes"), async (): Promise<void> => {
			this.close();
			if (!this.parentElement) return;
			const newsModal = await NewsModal.load();
			void newsModal.open();
		});

		this.updateInfoElement = document.createElement("p");
		this.updateInfoElement.style.display = "none";
		this.updateInfoElement.style.textAlign = "center";

		const btnCheckUpdates = Modal.getButton(t("about.checkUpdates"), async (): Promise<void> => {
			await this.checkUpdate();
		});
		this.updateButton = btnCheckUpdates;

		buttons.append(btnGitHub, btnReport, btnChanges, btnCheckUpdates);
		void this.setVersionNumber();

		return [icon, ver, buttons, this.updateInfoElement];
	}

	getFooterButtons(): HTMLButtonElement[] {
		return [
			Modal.getButton(t("common.close"), () => { this.close(); }),
		];
	}

	private async checkUpdate(): Promise<void> {
		this.updateInfoElement.textContent = t("about.checking");
		this.updateInfoElement.style.display = "";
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
	}

	private async setVersionNumber(): Promise<void> {
		const version = await window.actions.getVersion();
		this.versionElement.textContent = t("about.version", { version });
	}

	private showUpdateReady(): void {
		this.updateInfoElement.textContent = t("about.restartToUpdate");
		this.updateButton.textContent = t("about.restart");
	}
}
