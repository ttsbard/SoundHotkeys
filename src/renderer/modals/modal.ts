import { t } from "../../i18n";
import MSR from "../msr";

/** The base of every dialog. A dialog is built when it opens and translated at that moment:
 * nothing else can be open while the language is changed, which happens in the settings. */
export default abstract class Modal extends HTMLElement {
	private windowElement!: HTMLDivElement;
	private dimmerElement!: HTMLDivElement;
	private titleElement!: HTMLHeadingElement;

	private closeResolve!: () => void;
	private closePromise = new Promise<void>((rs, _rj) => { this.closeResolve = rs; });

	private _modalTitle = "No Title";
	public get modalTitle(): string {
		return this._modalTitle;
	}
	public set modalTitle(v: string) {
		this._modalTitle = v;
		if (this.isConnected) this.titleElement.textContent = v;
	}

	constructor(readonly isError: boolean) {
		super();
		document.addEventListener("keyup", this.keyUpHandler);
	}

	keyUpHandler = (e: KeyboardEvent): void => {
		if (e.key == "Escape" && this.canCloseWithKey())
			this.requestClose();
	};

	/** A button with a text label. The label is text, never markup: it is a translation. */
	static getButton(label: string, clickCallback: () => void, left = false, red = false): HTMLButtonElement {
		const button = document.createElement("button");
		button.textContent = label;
		if (left)
			button.style.float = "left";
		if (red)
			button.classList.add("button-warn");
		button.onclick = clickCallback;
		return button;
	}

	/** A button with a text label and a Material icon after it, built in code. */
	static getIconButton(iconName: string, label: string, clickCallback: () => void): HTMLButtonElement {
		const button = Modal.getButton("", clickCallback);
		const text = document.createElement("span");
		text.textContent = label;
		text.style.marginRight = "3px";
		const icon = document.createElement("i");
		icon.textContent = iconName;
		button.append(text, icon);
		return button;
	}

	static getLabel(text: string): HTMLParagraphElement {
		const label = document.createElement("p");
		label.classList.add("modal-label");
		label.textContent = text;
		return label;
	}

	static getText(text: string): HTMLParagraphElement {
		const textE = document.createElement("p");
		textE.textContent = text;
		return textE;
	}

	protected connectedCallback(): void {
		this.classList.add("modal");
		if (this.isError) this.classList.add("error");

		const window = document.createElement("div");
		window.classList.add("modal-window");
		const dimmer = document.createElement("div");
		dimmer.classList.add("modal-dimmer");
		dimmer.addEventListener("click", () => {
			if (this.canCloseWithBackdrop()) this.requestClose();
		});

		//Header
		const header = document.createElement("div");
		header.classList.add("modal-header");
		window.appendChild(header);

		const titleE = document.createElement("h1");
		this.titleElement = titleE;
		titleE.textContent = this._modalTitle;
		header.appendChild(titleE);
		//---

		//Body
		const body = document.createElement("div");
		body.classList.add("modal-body");
		body.append(...this.getContent());
		window.appendChild(body);
		//---

		//Footer
		const footer = document.createElement("div");
		footer.classList.add("modal-footer");
		const buttons = this.getFooterButtons();
		buttons.forEach(button => {
			footer.append(button);
		});
		window.appendChild(footer);

		dimmer.classList.add("hidden");
		window.classList.add("hidden");

		this.windowElement = window;
		this.dimmerElement = dimmer;
		this.append(window, dimmer);
	}

	protected disconnectedCallback(): void {
		document.removeEventListener("keyup", this.keyUpHandler);
	}

	protected abstract getContent(): HTMLElement[];
	protected abstract getFooterButtons(): HTMLButtonElement[];
	protected abstract canCloseWithKey(): boolean;

	protected canCloseWithBackdrop(): boolean {
		return true;
	}

	/** Called on user-initiated close (Escape, Close button, or backdrop click).
	 * Subclasses with unsaved drafts can override this to confirm before calling `close()`. */
	protected requestClose(): void {
		this.close();
	}

	open(): Promise<void> {
		MSR.instance.modalManager.openModal(this);
		void this.show();
		return this.closePromise;
	}

	close(): void {
		void (async (): Promise<void> => {
			await this.hide();
			MSR.instance.modalManager.closeModal(this);
		})();
		this.closeResolve();
	}

	/** Promise completes after the animation finishes. */
	private show(): Promise<void> {
		void this.offsetWidth; // Triggers Reflow
		this.windowElement.classList.remove("hidden");
		this.dimmerElement.classList.remove("hidden");

		return new Promise(r => {
			this.addEventListener("transitionend", () => r());
		});
	}

	/** Promise completes after the animation finishes (with a fallback if transitionend does not fire). */
	private hide(): Promise<void> {
		this.dispatchEvent(new CustomEvent("close"));
		this.windowElement.classList.add("hidden");
		this.dimmerElement.classList.add("hidden");

		return new Promise(r => {
			let settled = false;
			const done = (): void => {
				if (settled) return;
				settled = true;
				clearTimeout(timer);
				r();
			};
			const timer = setTimeout(done, 300);
			this.addEventListener("transitionend", done, { once: true });
		});
	}
}

/** The label of the key that plays a playable, as the editors call the hotkey field. */
export function hotkeyLabel(): HTMLParagraphElement {
	return Modal.getLabel(t("field.hotkey"));
}
