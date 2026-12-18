import { bindLanguage, t } from "../../i18n";
import Keys from "../../shared/keys";
import { Event, ExposedEvent } from "../../shared/events";
import { IBaseData, IGroupData, ISoundData, UuidHierarchyData } from "../../shared/models/dataInterfaces";
import { IPlayableArgs, Point } from "../../shared/interfaces";
import DraggableHint from "./draggableHint";
import MSR from "../msr";
import KeyStateListener from "../util/keyStateListener";
import Draggable from "./draggable";
import { fireCommand } from "../util/fireCommand";
import { confirmGroupDeletion } from "../util/groupDeletion";
import { confirmSoundDeletion } from "../util/soundDeletion";
import Actions from "../util/actions";
import MovePlayableModal from "../modals/movePlayableModal";
import type PlayableContainer from "./playableContainer";

/** The one open card action menu, wherever its card is: a second menu closes the first. */
interface OpenCardMenu {
	element: HTMLDivElement,
	/** What gets the focus back when the menu is closed with Escape. */
	trigger: HTMLElement,
}

let openCardMenu: OpenCardMenu | null = null;

function closeCardMenu(restoreFocus: boolean): void {
	const menu = openCardMenu;
	if (!menu) return;
	openCardMenu = null;
	menu.element.remove();
	window.removeEventListener("mousedown", onMenuOutsideMouseDown, true);
	window.removeEventListener("keydown", onMenuKeyDown, true);
	if (restoreFocus && menu.trigger.isConnected) menu.trigger.focus({ preventScroll: true });
}

function onMenuOutsideMouseDown(e: MouseEvent): void {
	const menu = openCardMenu;
	if (!menu) return;
	// The trigger button toggles its own menu: its click sees it closed either way.
	if (menu.element.contains(e.target as Node) || menu.trigger.contains(e.target as Node)) return;
	closeCardMenu(false);
}

function onMenuKeyDown(e: KeyboardEvent): void {
	if (e.key === "Escape") closeCardMenu(true);
}

export default class PlayableItem extends Draggable {
	private rootElement!: HTMLDivElement;
	private titleElement!: HTMLSpanElement;
	private detailsElement!: HTMLSpanElement;
	private editButton!: HTMLButtonElement;
	private playButton!: HTMLButtonElement;
	private playIcon!: HTMLElement;
	private menuButton!: HTMLButtonElement;
	private expandButton: HTMLButtonElement | null = null;
	private groupArrow!: HTMLDivElement;
	private currentKeyStateListener: KeyStateListener | null = null;
	private dragHint: DraggableHint | null = null;
	private _inCopyMode = false;
	private _inGroupMode = false;
	/** Set when this card started a drag: the click that follows the release must not open
	 * the editor. Cleared by the next press on the card and consumed by one click. */
	private suppressNextClick = false;
	private _isPlaying = false;

	// The state of a drag. Every setter updates the hint, as the `calls("updateDragState")`
	// decorator of the fork did.
	private _isMovingToNewLocation = false;
	private _canRemoveFromCurrentLocation = false;
	private _canAddToNewLocation = false;
	private _newLocationName = "";
	private _groupTarget: "none" | "sound" | "group" = "none";
	private _canBeInGroupMode = true;

	private _expandRequested = new Event<PlayableItem>();
	public get onExpandRequested(): ExposedEvent<PlayableItem> { return this._expandRequested.expose(); }

	public get inCopyMode(): boolean { return this._inCopyMode; }
	public get inGroupMode(): boolean { return this._inGroupMode; }

	public get showGroupArrow(): boolean { return !this.groupArrow.hidden; }
	public set showGroupArrow(value: boolean) {
		this.groupArrow.hidden = !value;
	}

	get isMovingToNewLocation(): boolean { return this._isMovingToNewLocation; }
	set isMovingToNewLocation(value: boolean) {
		this._isMovingToNewLocation = value;
		this.updateDragState();
	}

	get canRemoveFromCurrentLocation(): boolean { return this._canRemoveFromCurrentLocation; }
	set canRemoveFromCurrentLocation(value: boolean) {
		this._canRemoveFromCurrentLocation = value;
		this.updateDragState();
	}

	get canAddToNewLocation(): boolean { return this._canAddToNewLocation; }
	set canAddToNewLocation(value: boolean) {
		this._canAddToNewLocation = value;
		this.updateDragState();
	}

	get newLocationName(): string { return this._newLocationName; }
	set newLocationName(value: string) {
		this._newLocationName = value;
		this.updateDragState();
	}

	get groupTarget(): "none" | "sound" | "group" { return this._groupTarget; }
	set groupTarget(value: "none" | "sound" | "group") {
		this._groupTarget = value;
		this.updateDragState();
	}

	get canBeInGroupMode(): boolean { return this._canBeInGroupMode; }
	set canBeInGroupMode(value: boolean) {
		this._canBeInGroupMode = value;
		this.updateDragState();
	}

	constructor(public playable: IBaseData, isPlaying: boolean = false) {
		super();
		// A release after a drag lands as a click somewhere; it must never open the editor.
		this.onDragStart.addHandler(() => { this.suppressNextClick = true; });
		this.init(isPlaying);
	}

	protected connectedCallback(): void {
		super.connectedCallback();
		this.addGlobalListeners();
		// The name is the user's, the key names are not translated; the button labels are.
		this.detachLanguage = bindLanguage(() => this.update());
	}

	protected disconnectedCallback(): void {
		super.disconnectedCallback();
		this.removeGlobalListeners();
		this.detachLanguage?.();
		this.detachLanguage = null;

		if (this.currentKeyStateListener)
			this.currentKeyStateListener.onStateChanged.removeHandler(this.handleKeyStateChanged);
	}

	private detachLanguage: (() => void) | null = null;

	/** Follows what the backend says about this playable, from wherever it was launched:
	 * a hotkey, another window, the natural end or a stop of everything. */
	public setPlayingState(playingState: boolean): void {
		this._isPlaying = playingState;
		this.rootElement.classList.toggle("playing", playingState);
		this.playIcon.textContent = playingState ? "stop" : "play_arrow";
		this.updateLabels();
	}

	public update(): void {
		this.titleElement.textContent = this.playable.name;
		const keys = Keys.toKeyString(this.playable.keys);
		this.detailsElement.textContent = keys;
		// A combination too long for the card is cut with an ellipsis: its title keeps the
		// whole of it on show. "Not assigned" names no combination and needs none.
		if (this.playable.keys.length > 0) this.detailsElement.title = keys;
		else this.detailsElement.removeAttribute("title");
		this.updateLabels();
	}

	/** Titles and names of the buttons: said again when the name or the language changes. */
	private updateLabels(): void {
		const playLabel = t(this._isPlaying ? "cards.stop" : "cards.play", { name: this.playable.name });
		this.playButton.title = playLabel;
		this.playButton.setAttribute("aria-label", playLabel);
		const menuLabel = t("cards.actions");
		this.menuButton.title = menuLabel;
		this.menuButton.setAttribute("aria-label", menuLabel);
		if (this.expandButton) {
			const expandLabel = t("group.toggle");
			this.expandButton.title = expandLabel;
			this.expandButton.setAttribute("aria-label", expandLabel);
		}
	}

	public updateDragState(): void {
		if (!this.dragHint || !this.currentKeyStateListener) return;
		const h = this.dragHint;
		const canCopy = this.canAddToNewLocation;
		const canMove = !this.isMovingToNewLocation || (this.canAddToNewLocation && this.canRemoveFromCurrentLocation);
		const prefersCopy = this.currentKeyStateListener.isCtrlPressed;
		const destinationName = this.isMovingToNewLocation ? this.newLocationName : "";
		const inGroupMode = this.canBeInGroupMode && this.currentKeyStateListener.isShiftPressed && this.canAddToNewLocation;
		const groupTarget = inGroupMode ? this.groupTarget : "none";
		const inCopyMode = prefersCopy && canCopy;
		// The manager answers every update with the drag logic, and the drag logic answers
		// with an update: what did not change is not republished, or the two would call
		// each other forever.
		if (h.canCopy === canCopy && h.canMove === canMove && h.prefersCopy === prefersCopy
			&& h.groupTarget === groupTarget && h.destinationName === destinationName
			&& this._inGroupMode === inGroupMode && this._inCopyMode === inCopyMode) return;
		h.canCopy = canCopy;
		h.canMove = canMove;
		h.prefersCopy = prefersCopy;
		h.destinationName = destinationName;
		h.groupTarget = groupTarget;
		this._inGroupMode = inGroupMode;
		this._inCopyMode = inCopyMode;
		// While the release is being handled the ghost is already gone, and the manager
		// has nothing to update.
		if (MSR.instance.draggableManager.currentGhost) MSR.instance.draggableManager.update();
	}

	protected createGhost(_position: Point, offset: Point): PlayableItem {
		const newItem = new PlayableItem(this.playable);
		// Since the element will be outside of the container, we need to set some with.
		newItem.style.width = `${this.offsetWidth}px`;
		newItem.setAsDraggableGhost(offset);
		return newItem;
	}

	private init(isPlaying: boolean): void {
		this.playButton = document.createElement("button");
		this.playButton.type = "button";
		this.playButton.classList.add("play-toggle");
		this.playIcon = document.createElement("i");
		this.playButton.append(this.playIcon);
		this.playButton.addEventListener("click", e => {
			e.stopPropagation();
			if (this._isPlaying) window.actions.stop(this.playable.uuid);
			else window.actions.play(this.playable.uuid);
		});

		// The title and the shortcut are one command: the editor of the sound. The shortcut
		// is plain text: what it says is changed in the editor, never recorded.
		this.editButton = document.createElement("button");
		this.editButton.type = "button";
		this.editButton.classList.add("card-edit");

		this.titleElement = document.createElement("span");
		this.detailsElement = document.createElement("span");
		this.detailsElement.classList.add("desc");

		this.editButton.append(this.titleElement, this.detailsElement);

		if (this.playable.isGroup) {
			this.expandButton = document.createElement("button");
			this.expandButton.type = "button";
			this.expandButton.classList.add("expand");
			const expandIcon = document.createElement("i");
			expandIcon.textContent = "view_list";
			this.expandButton.append(expandIcon);
			this.expandButton.addEventListener("click", e => {
				e.stopPropagation();
				this._expandRequested.raise(this);
			});
		}

		this.menuButton = document.createElement("button");
		this.menuButton.type = "button";
		this.menuButton.classList.add("card-menu");
		const menuIcon = document.createElement("i");
		menuIcon.textContent = "more_vert";
		this.menuButton.append(menuIcon);
		this.menuButton.addEventListener("click", e => {
			e.stopPropagation();
			this.toggleCardMenu();
		});

		const root = document.createElement("div");
		root.classList.add("root");
		this.rootElement = root;
		root.append(this.playButton, this.editButton);
		if (this.expandButton) root.append(this.expandButton);
		root.append(this.menuButton);

		const groupArrow = document.createElement("div");
		groupArrow.className = "group-arrow";
		groupArrow.hidden = true;
		this.groupArrow = groupArrow;

		this.append(root, groupArrow);

		// A press on a command of the card is not a drag: it never reaches the drag machinery.
		this.addEventListener("mousedown", e => {
			if ((e.target as HTMLElement).closest("button.play-toggle, button.card-menu, button.expand")) {
				e.stopImmediatePropagation();
				return;
			}
			this.suppressNextClick = false;
		}, true);

		// The click of a released drag is dropped here, before the card or its buttons see it.
		this.addEventListener("click", e => {
			if (!this.suppressNextClick) return;
			e.preventDefault();
			e.stopImmediatePropagation();
			this.suppressNextClick = false;
		}, true);

		// Everything that is not a command of the card opens the editor: the title, the
		// shortcut and the free area. The commands stop their own clicks.
		root.addEventListener("click", e => {
			if ((e.target as HTMLElement).closest("button.play-toggle, button.card-menu, button.expand")) return;
			void this.editAndRestoreFocus();
		});

		// The middle button stops the sound; scrolling with it is prevented globally.
		this.addEventListener("auxclick", e => {
			if (e.button === 1) {
				window.actions.stop(this.playable.uuid);
			}
		});

		this.addEventListener("contextmenu", e => {
			e.preventDefault();
			this.openCardMenu({ x: e.clientX, y: e.clientY }, this.editButton, false);
		});

		this.setPlayingState(isPlaying);
	}

	// Card action menu

	/** Opens the menu anchored to the ⋮ button, or closes it when this button has it open. */
	private toggleCardMenu(): void {
		if (openCardMenu?.trigger === this.menuButton) {
			closeCardMenu(true);
			return;
		}
		const rect = this.menuButton.getBoundingClientRect();
		this.openCardMenu({ x: rect.right, y: rect.bottom + 4 }, this.menuButton, true);
	}

	/** Asks the backend what this playable is now (linked soundboard, group, path) and shows
	 * the menu with what is allowed for it. The commands of a card of a linked soundboard
	 * change nothing: only the editor and the file manager are offered there. */
	private openCardMenu(point: Point, trigger: HTMLElement, alignRight: boolean): void {
		closeCardMenu(false);
		const uuid = this.playable.uuid;
		void (async (): Promise<void> => {
			const playable = await window.actions.getPlayable(uuid);
			if (!playable || !this.isConnected || openCardMenu) return;
			this.showCardMenu(playable, point, trigger, alignRight);
		})();
	}

	private showCardMenu(playable: IPlayableArgs, point: Point, trigger: HTMLElement, alignRight: boolean): void {
		const menu = document.createElement("div");
		menu.classList.add("group-context-menu", "card-context-menu");
		// Built when it opens, gone when the language could change.
		const addItem = (label: string, iconName: string, onClick: () => void, hidden = false): void => {
			if (hidden) return;
			const item = document.createElement("button");
			item.type = "button";
			item.classList.add("group-context-menu-item");
			const icon = document.createElement("i");
			icon.innerText = iconName;
			const labelElement = document.createElement("span");
			labelElement.innerText = label;
			item.append(icon, labelElement);
			item.addEventListener("click", e => {
				e.stopPropagation();
				closeCardMenu(false);
				onClick();
			});
			menu.append(item);
		};

		const canModify = !playable.isInLinkedSoundboard;
		const container = this.closest<PlayableContainer>("ms-soundcontainer");

		addItem(t("cards.menu.edit"), "edit", () => { void this.editAndRestoreFocus(); });
		addItem(t("cards.menu.duplicate"), "content_copy", () => {
			// A copy lands right after the original: one past its place in the container.
			const index = container?.backendIndexOf(this.playable.uuid) ?? -1;
			fireCommand(window.actions.copyOrMovePlayable(this.playable.uuid, container?.parentUuid ?? "", false, index + 1));
		}, !canModify);
		addItem(t("cards.menu.move"), "drive_file_move", () => { void this.moveAndRestoreFocus(); }, !canModify);
		addItem(t("cards.menu.reveal"), "folder_open", () => {
			fireCommand(window.actions.revealInExplorer((playable.data as ISoundData).path));
		}, playable.data.isGroup);
		addItem(t("common.delete"), "delete", () => { void this.deleteWithConfirmation(playable); }, !canModify);

		document.body.append(menu);
		// At the point that was asked, clamped to the viewport. The menu of the ⋮ button
		// hangs under it by its right edge, the menu of a right click opens at the cursor.
		const menuRect = menu.getBoundingClientRect();
		const left = alignRight ? point.x - menuRect.width : point.x;
		menu.style.left = `${Math.max(8, Math.min(left, window.innerWidth - menuRect.width - 8))}px`;
		menu.style.top = `${Math.max(8, Math.min(point.y, window.innerHeight - menuRect.height - 8))}px`;

		openCardMenu = { element: menu, trigger };
		window.addEventListener("mousedown", onMenuOutsideMouseDown, true);
		window.addEventListener("keydown", onMenuKeyDown, true);
	}

	/** Opens the editor of the playable and gives the focus back to the card once it is
	 * closed: the user goes on from where the dialog took them. The container goes along:
	 * the editor of a sound says which group it is deleted from. */
	private async editAndRestoreFocus(): Promise<void> {
		const container = this.closest<PlayableContainer>("ms-soundcontainer");
		await Actions.editPlayable(this.playable.uuid, this.playable.isGroup, container?.parentUuid);
		if (this.isConnected) this.editButton.focus({ preventScroll: true });
	}

	private async moveAndRestoreFocus(): Promise<void> {
		const container = this.closest<PlayableContainer>("ms-soundcontainer");
		const modal = new MovePlayableModal(this.playable.uuid, container?.parentUuid ?? "");
		const destination = await modal.ask();
		if (destination !== null) fireCommand(window.actions.copyOrMovePlayable(this.playable.uuid, destination, true, 0));
		if (this.isConnected) this.editButton.focus({ preventScroll: true });
	}

	/** Deletes the playable after its confirmation: a group is asked about with what it
	 * holds, a sound with one question that names it and the group it is deleted from,
	 * when the card sits inside a group. Cancelling changes nothing. */
	private async deleteWithConfirmation(playable: IPlayableArgs): Promise<void> {
		if (playable.data.isGroup) {
			if (!await confirmGroupDeletion(playable.data as IGroupData)) return;
		} else if (!await confirmSoundDeletion(playable.data, await this.parentGroupName())) return;
		fireCommand(window.actions.deletePlayable(this.playable.uuid));
	}

	/** The name of the group the card sits in, read at the moment of the deletion so a
	 * rename is not missed. The soundboard at the root is not a playable and names no
	 * group: the confirmation then speaks of the sound alone. */
	private async parentGroupName(): Promise<string | undefined> {
		const container = this.closest<PlayableContainer>("ms-soundcontainer");
		if (!container?.parentUuid) return undefined;
		const parent = await window.actions.getPlayable(container.parentUuid);
		return parent?.data.isGroup ? parent.data.name : undefined;
	}

	private addGlobalListeners(): void {
		window.events.playing.addHandler(this.handlePlaying);
		window.events.notPlaying.addHandler(this.handleNotPlaying);
		window.events.playableChanged.addHandler(this.handlePlayableChanged);
	}

	private removeGlobalListeners(): void {
		window.events.playing.removeHandler(this.handlePlaying);
		window.events.notPlaying.removeHandler(this.handleNotPlaying);
		window.events.playableChanged.removeHandler(this.handlePlayableChanged);
	}

	private setAsDraggableGhost(offset: Point): void {
		this.dragHint = new DraggableHint();
		this.dragHint.style.top = offset.y + "px";
		this.dragHint.style.left = offset.x + "px";
		this.append(this.dragHint);
		this.rootElement.classList.add("drag");
		this.currentKeyStateListener = new KeyStateListener();
		this.currentKeyStateListener.onStateChanged.addHandler(this.handleKeyStateChanged);
	}

	// Handlers

	private handleKeyStateChanged = (): void => {
		this.updateDragState();
	};

	private handlePlaying = (h: UuidHierarchyData): void => {
		if (h.includes(this.playable.uuid))
			this.setPlayingState(true);
	};

	private handleNotPlaying = (h: UuidHierarchyData): void => {
		if (h.includes(this.playable.uuid))
			this.setPlayingState(false);
	};

	private handlePlayableChanged = (playable: IBaseData): void => {
		if (playable.uuid === this.playable.uuid) {
			this.playable = playable;
			this.update();
		}
	};
}
