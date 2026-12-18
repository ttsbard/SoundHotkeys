import { t } from "../../i18n";
import { INameNode } from "../../shared/interfaces";
import { ISoundboardData } from "../../shared/models/dataInterfaces";
import Modal from "./modal";

/** One place the playable may move to: a soundboard or a group inside one. */
interface MoveDestination {
	uuid: string,
	name: string,
	/** The nesting level: 0 for a soundboard, one more per group on the way. */
	depth: number,
	isGroup: boolean,
}

/** Dialog that picks where a playable moves: the non-linked soundboards and the groups
 * inside them, without the playable itself (or anything it holds) and without its current
 * parent. Resolves with the chosen container uuid, or null when it is cancelled. */
export default class MovePlayableModal extends Modal {
	private readonly uuid: string;
	private readonly currentParentUuid: string;
	private listElement!: HTMLDivElement;
	private emptyElement!: HTMLSpanElement;
	private settle: ((uuid: string | null) => void) | null = null;

	constructor(uuid: string, currentParentUuid: string) {
		super(false);
		this.uuid = uuid;
		this.currentParentUuid = currentParentUuid;
		this.modalTitle = t("cards.move.title");
	}

	/** Opens the modal and resolves with the destination, or null when it is cancelled. */
	public ask(): Promise<string | null> {
		return new Promise<string | null>(resolve => {
			let settled = false;
			const done = (uuid: string | null): void => {
				if (settled) return;
				settled = true;
				this.close();
				resolve(uuid);
			};
			this.settle = done;

			// Escape and the dimmer close the modal without a choice: treat as cancel.
			this.addEventListener("close", () => done(null), { once: true });
			this.cancelButton = Modal.getButton(t("common.cancel"), () => done(null));

			void this.open();
			void this.loadDestinations();
		});
	}

	private cancelButton!: HTMLButtonElement;

	protected getContent(): HTMLElement[] {
		this.listElement = document.createElement("div");
		this.listElement.classList.add("card-move-list");

		this.emptyElement = document.createElement("span");
		this.emptyElement.classList.add("info");
		this.emptyElement.innerText = t("cards.move.empty");
		this.listElement.append(this.emptyElement);

		return [this.listElement];
	}

	protected getFooterButtons(): HTMLButtonElement[] {
		return [this.cancelButton];
	}

	protected canCloseWithKey(): boolean {
		return true;
	}

	/** Reads every non-linked soundboard and the groups inside them. The parent the playable
	 * is in now is left out: moving there changes nothing. The playable itself and everything
	 * it holds are left out: nothing moves into its own subtree. */
	private async loadDestinations(): Promise<void> {
		let boards: ISoundboardData[] = [];
		try {
			boards = await window.actions.getSoundboards();
		} catch {
			// The list stays empty: the message says there is nothing to pick.
		}
		for (const board of boards) {
			if (board.linkedFolder !== null) continue;
			if (board.uuid !== this.currentParentUuid) this.addDestination(board.uuid, board.name, 0, false);
			await this.collectGroups(board.uuid, 1);
		}
		this.emptyElement.hidden = this.listElement.querySelector("button") !== null;
	}

	private async collectGroups(containerUuid: string, depth: number): Promise<void> {
		let children: INameNode[];
		try {
			children = await window.actions.getContainerNames(containerUuid);
		} catch {
			// What cannot be read is not offered; what has been read so far stays.
			return;
		}
		for (const child of children) {
			if (!child.isGroup || child.uuid === this.uuid) continue;
			if (child.uuid !== this.currentParentUuid) this.addDestination(child.uuid, child.name, depth, true);
			await this.collectGroups(child.uuid, depth + 1);
		}
	}

	private addDestination(uuid: string, name: string, depth: number, isGroup: boolean): void {
		const item = document.createElement("button");
		item.type = "button";
		item.classList.add("group-context-menu-item");
		// The nesting is read at a glance: one step in for every group on the way.
		item.style.paddingLeft = `${8 + depth * 16}px`;
		const icon = document.createElement("i");
		icon.innerText = isGroup ? "layers" : "graphic_eq";
		const label = document.createElement("span");
		label.innerText = name;
		item.append(icon, label);
		item.addEventListener("click", () => this.settle?.(uuid));
		this.listElement.append(item);
	}
}
