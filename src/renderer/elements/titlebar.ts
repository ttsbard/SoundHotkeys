import { bindLanguage, t } from "../../i18n";

export default class Titlebar extends HTMLElement {
	private dragAreaElement!: HTMLDivElement;
	private sizeButton!: HTMLButtonElement;

	private isMaximized = false;

	constructor() {
		super();

		window.events.windowStateChanged.addHandler(s => {
			if (s == "maximized" || s == "restored") {
				this.isMaximized = s == "maximized";
				this.update();
			}
		});
	}

	connectedCallback(): void {
		const dragArea = document.createElement("div");
		dragArea.classList.add("drag");
		// What Tauri drags the window by, and maximizes on a double click.
		dragArea.setAttribute("data-tauri-drag-region", "");
		this.dragAreaElement = dragArea;

		// The name of the application is not translated.
		const title = document.createElement("span");
		title.textContent = this.getAttribute("main") ?? "SoundHotkeys";

		const btnClose = document.createElement("button");
		const btnSize = document.createElement("button");
		const btnMin = document.createElement("button");

		btnClose.tabIndex = -1;
		btnClose.textContent = "close";
		btnClose.classList.add("red");
		btnClose.onclick = (): void => {
			window.actions.close();
		};

		btnSize.tabIndex = -1;
		btnSize.textContent = "fullscreen";
		btnSize.onclick = (): void => {
			window.actions.toggleMaximizedState();
		};
		this.sizeButton = btnSize;

		btnMin.tabIndex = -1;
		btnMin.textContent = "horizontal_rule";
		btnMin.onclick = (): void => {
			window.actions.minimize();
		};

		this.append(title, dragArea, btnClose, btnSize, btnMin);

		// The commands say what they do in the language of the interface.
		this.detachLanguage = bindLanguage(() => {
			btnClose.setAttribute("aria-label", t("window.close"));
			btnSize.setAttribute("aria-label", t("window.toggleMaximized"));
			btnMin.setAttribute("aria-label", t("window.minimize"));
		});
	}

	private detachLanguage: (() => void) | null = null;

	disconnectedCallback(): void {
		this.detachLanguage?.();
		this.detachLanguage = null;
	}

	update(): void {
		if (this.isMaximized) {
			this.sizeButton.textContent = "fullscreen_exit";
			this.dragAreaElement.style.top = "0";
		} else {
			this.sizeButton.textContent = "fullscreen";
			this.dragAreaElement.style.top = "";
		}
	}
}
