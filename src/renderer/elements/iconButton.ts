import { bindLanguage, t, type MessageKey } from "../../i18n";
import { Tooltip } from "../elements";
import { Side, sides } from "../models";

export default class IconButton extends HTMLElement {
	private iconElement!: HTMLElement;
	private _isRed = false;
	private tooltip: Tooltip | null = null;
	private detachLanguage: (() => void) | null = null;

	set isRed(value: boolean) {
		this._isRed = value;
		if (value) {
			this.classList.add("red");
		} else {
			this.classList.remove("red");
		}
	}

	get isRed(): boolean {
		return this._isRed;
	}

	public setIcon(icon: string): void {
		this.iconElement.innerText = icon;
	}

	protected connectedCallback(): void {
		const icon = document.createElement("i");
		this.iconElement = icon;

		if (this.hasAttribute("icon")) {
			icon.innerText = this.getAttribute("icon")!;
		}

		if (this.hasAttribute("red")) {
			this.classList.add("red");
		}

		// The attribute holds the key of a message (`locales/en.json`): the tooltip is
		// translated when it appears and again when the language changes.
		const tooltipKey = this.getAttribute("tooltip-text") as MessageKey | null;
		if (tooltipKey !== null) {
			const tooltip = new Tooltip();
			tooltip.attach(this);
			tooltip.tooltipText = t(tooltipKey);
			this.tooltip = tooltip;
			this.detachLanguage = bindLanguage(() => { tooltip.tooltipText = t(tooltipKey); });

			if (this.hasAttribute("tooltip-side")) {
				const sideParam = this.getAttribute("tooltip-side") as Side;
				if (sides.includes(sideParam)) {
					tooltip.side = sideParam;
				}
			}
		}

		this.append(icon);
	}

	protected disconnectedCallback(): void {
		this.detachLanguage?.();
		this.detachLanguage = null;
	}
}
