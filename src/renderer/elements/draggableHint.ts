import { bindLanguage, t } from "../../i18n";

const copyIcon = "file_copy";
const moveIcon = "drive_file_move";
const blockIcon = "block";

export default class DraggableHint extends HTMLElement {
	private _canMove = false;
	private _canCopy = false;
	private _prefersCopy = false;
	private _groupTarget: "none" | "sound" | "group" = "none";
	private _destinationName = "";
	private detachLanguage: (() => void) | null = null;

	// Every setter renders the hint again, as the `calls("render")` decorator did.
	get canMove(): boolean { return this._canMove; }
	set canMove(value: boolean) {
		this._canMove = value;
		this.render();
	}

	get canCopy(): boolean { return this._canCopy; }
	set canCopy(value: boolean) {
		this._canCopy = value;
		this.render();
	}

	get prefersCopy(): boolean { return this._prefersCopy; }
	set prefersCopy(value: boolean) {
		this._prefersCopy = value;
		this.render();
	}

	get groupTarget(): "none" | "sound" | "group" { return this._groupTarget; }
	set groupTarget(value: "none" | "sound" | "group") {
		this._groupTarget = value;
		this.render();
	}

	get destinationName(): string { return this._destinationName; }
	set destinationName(value: string) {
		this._destinationName = value;
		this.render();
	}

	protected connectedCallback(): void {
		this.detachLanguage = bindLanguage(() => this.render());
	}

	protected disconnectedCallback(): void {
		this.detachLanguage?.();
		this.detachLanguage = null;
	}

	render(): void {
		// The elements are not reused: an icon or a text that is gone has to go.
		for (const child of [...this.childNodes]) child.remove();

		const iconElement = document.createElement("i");
		iconElement.id = "icon";
		const textSpan = document.createElement("span");
		textSpan.id = "text";

		const [icon, text] = this.getIconAndText();
		if (!text) {
			this.hidden = true;
			return;
		}
		this.hidden = false;

		iconElement.textContent = icon;
		textSpan.textContent = text;

		this.append(iconElement, textSpan);
	}

	private getIconAndText(): [string, string] {
		let text = "";
		let icon = "";

		if (!this.canCopy && !this.canMove) {
			text = t(this.prefersCopy ? "dragHint.cannotCopy" : "dragHint.cannotMove");
			icon = blockIcon;
		}

		if (this.canCopy && this.prefersCopy) {
			text = t("dragHint.copy");
			icon = copyIcon;
		}

		if (this.groupTarget !== "none") {
			text = t(this.groupTarget === "group" ? "dragHint.addToGroup" : "dragHint.createGroup");
		}

		if (this.destinationName) {
			if (!text) {
				text = t("dragHint.move");
				icon = moveIcon;
			}
			text = t("dragHint.toDestination", { action: text, name: this.destinationName });
		}
		return [icon, text];
	}
}
