import { bindLanguage, t } from "../../i18n";
import Keys from "../../shared/keys";
import { ISoundboardData, UuidHierarchyData } from "../../shared/models/dataInterfaces";
import { PlayableItem, Tooltip } from "../elements";
import MSR from "../msr";
import Actions from "../util/actions";
import Draggable from "./draggable";

export default class SoundboardItem extends Draggable {
	private iconElement!: HTMLSpanElement;
	private titleElement!: HTMLSpanElement;
	private descriptionElement!: HTMLSpanElement;
	private linkedTooltip: Tooltip | null = null;
	private detachLanguage: (() => void) | null = null;

	get isSelected(): boolean {
		return this.classList.contains("selected");
	}
	set isSelected(v: boolean) {
		if (v) this.classList.add("selected");
		else this.classList.remove("selected");
	}

	constructor(public soundboard: ISoundboardData) {
		super();
		this.lockHorizontal = true;
	}

	protected connectedCallback(): void {
		super.connectedCallback();

		this.addEventListener("auxclick", this.handleAuxClick);
		this.addEventListener("contextmenu", this.handleContextMenu);
		this.addEventListener("click", this.handleClick);
		this.addEventListener("mousemove", this.handleMouseMove);
		this.addEventListener("dragover", this.handleDragOver);

		window.events.soundboardChanged.addHandler(this.handleSoundboardChanged);
		window.events.playing.addHandler(this.handlePlaying);
		window.events.notPlaying.addHandler(this.handleNotPlaying);

		this.init();
		// The names are the user's; the key names are not translated, and "No Keybind" and
		// the tooltip of a linked soundboard are.
		this.detachLanguage = bindLanguage(() => {
			if (this.linkedTooltip) this.linkedTooltip.tooltipText = t("soundboard.linked");
			this.updateElements();
		});
	}

	protected disconnectedCallback(): void {
		super.disconnectedCallback();

		this.detachLanguage?.();
		this.detachLanguage = null;
		window.events.soundboardChanged.removeHandler(this.handleSoundboardChanged);
		window.events.playing.removeHandler(this.handlePlaying);
		window.events.notPlaying.removeHandler(this.handleNotPlaying);
	}

	protected createGhost(): Draggable {
		const ghost = new SoundboardItem(this.soundboard);
		ghost.style.width = this.clientWidth + "px";
		return ghost;
	}

	private init(): void {
		this.classList.add("item");

		const indicator = document.createElement("div");
		indicator.classList.add("indicator");

		const title = document.createElement("span");
		title.classList.add("title");
		this.titleElement = title;

		const desc = document.createElement("span");
		desc.classList.add("desc");
		this.descriptionElement = desc;

		const icon = document.createElement("i");
		icon.classList.add("icon");
		this.iconElement = icon;
		if (this.soundboard.linkedFolder) {
			icon.textContent = "link";
			const tt = new Tooltip();
			tt.tooltipText = t("soundboard.linked");
			tt.attach(icon);
			this.linkedTooltip = tt;
		}

		this.append(indicator, title, desc, icon);

		this.updateElements();
	}

	private safeSelect(ignoreLinked: boolean): void {
		const isLinked = this.soundboard.linkedFolder !== null;
		if (!this.isSelected && (!ignoreLinked || !isLinked))
			this.select();
	}

	select(): void {
		window.actions.setCurrentSoundboard(this.soundboard.uuid);
	}

	updateElements(): void {
		this.titleElement.textContent = this.soundboard.name;
		this.classList.remove("linked");
		if (this.soundboard.linkedFolder) this.classList.add("linked");
		const keys = Keys.toKeyString(this.soundboard.keys);
		this.descriptionElement.textContent = keys;
		// A combination too long for the sidebar is cut with an ellipsis: its title keeps
		// the whole of it on show. "Not assigned" names no combination and needs none.
		if (this.soundboard.keys.length > 0) this.descriptionElement.title = keys;
		else this.descriptionElement.removeAttribute("title");
		this.iconElement.textContent = this.soundboard.linkedFolder ? "link" : "graphic_eq";
	}

	setPlayingIndicatorState(state: boolean): void {
		if (state) {
			this.titleElement.style.fontWeight = "1000";
		} else {
			this.titleElement.style.fontWeight = "";
		}
	}

	// Handlers

	private handleSoundboardChanged = (sb: ISoundboardData): void => {
		if (sb.uuid === this.soundboard.uuid) {
			this.soundboard = sb;
			this.updateElements();
		}
	};

	private handlePlaying = (h: UuidHierarchyData): void => {
		if (h.includes(this.soundboard.uuid)) {
			this.setPlayingIndicatorState(true);
		}
	};

	private handleNotPlaying = (h: UuidHierarchyData): void => {
		if (h.includes(this.soundboard.uuid)) {
			this.setPlayingIndicatorState(false);
		}
	};

	private handleAuxClick = (e: MouseEvent): void => {
		if (e.button === 1) {
			window.actions.stop(this.soundboard.uuid);
		}
	};

	private handleContextMenu = (): void => {
		void Actions.editSoundboard(this.soundboard.uuid);
	};

	private handleClick = (): void => {
		if (!this.isSelected) this.select();
	};

	private handleMouseMove = (): void => {
		const isLinked = this.soundboard.linkedFolder !== null;
		if (MSR.instance.draggableManager.currentGhost && !isLinked) {
			const d = MSR.instance.draggableManager.currentGhost;
			if (!(d instanceof PlayableItem)) return;
			if (!this.isSelected) this.select();
		}
	};

	private handleDragOver = (_e: DragEvent): void => {
		this.safeSelect(true);
	};
}
