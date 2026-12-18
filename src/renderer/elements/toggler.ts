import { Event, ExposedEvent } from "../../shared/events";
import { bindLanguage, t, type MessageKey } from "../../i18n";
import { InfoBalloon } from "../elements";

export default class Toggler extends HTMLElement {
	private _isOn = false;
	private _disabled = false;
	private labelText = "";
	private containerElement!: HTMLDivElement;
	private pointerElement!: HTMLDivElement;
	private labelElement!: HTMLSpanElement;
	private detachLanguage: (() => void) | null = null;

	private _onToggle = new Event<Toggler>();
	public get onToggle(): ExposedEvent<Toggler> { return this._onToggle.expose(); }

	constructor(label: string, private infoElement?: InfoBalloon) {
		super();
		this.labelText = label;
	}

	/** A toggler that cannot be switched by a click, and looks it. Whether it is on is kept, and
	 * said: the value it stands for is still what is saved. */
	get disabled(): boolean {
		return this._disabled;
	}

	set disabled(value: boolean) {
		this._disabled = value;
		if (!this.isConnected) return;
		this.classList.toggle("disabled", value);
	}

	protected connectedCallback(): void {
		const div = document.createElement("div");
		div.classList.add("toggler-box");
		this.containerElement = div;

		const content = document.createElement("div");
		content.classList.add("toggler-pointer");
		this.pointerElement = content;

		if (this.isOn) {
			this.pointerElement.classList.add("toggled");
			this.containerElement.classList.add("toggled");
		}
		if (this._disabled) this.classList.add("disabled");

		div.append(content);

		const label = document.createElement("span");
		label.classList.add("toggler-label");
		this.labelElement = label;

		this.append(div, label);
		if (this.infoElement) this.append(this.infoElement);
		this.onclick = (): void => {
			if (!this.disabled) this.toggle();
		};

		// Built in markup, the `text` attribute holds the key of a message; a toggler built
		// in code was given its label, already translated.
		const key = this.getAttribute("text") as MessageKey | null;
		this.detachLanguage = bindLanguage(() => {
			label.textContent = key !== null ? t(key) : this.labelText;
		});
	}

	protected disconnectedCallback(): void {
		this.detachLanguage?.();
		this.detachLanguage = null;
	}

	toggle(): void {
		this.isOn = !this.isOn;
		this._onToggle.raise(this);
	}

	get isOn(): boolean {
		return this._isOn;
	}

	set isOn(value: boolean) {
		this._isOn = value;
		if (!this.isConnected) return;
		if (value) {
			this.pointerElement.classList.add("toggled");
			this.containerElement.classList.add("toggled");
		} else {
			this.pointerElement.classList.remove("toggled");
			this.containerElement.classList.remove("toggled");
		}
	}
}
