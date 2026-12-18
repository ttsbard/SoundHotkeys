import Keys from "../../shared/keys";
import { stringContains } from "../../shared/sharedUtils";
import { Event, ExposedEvent } from "../../shared/events";
import { ContainerSortedArgs, IPlayableArgs, PlayablesAddedArgs, Point } from "../../shared/interfaces";
import {
	GroupMode,
	IBaseData,
	IGroupData,
	IGroupProgressView,
	UuidHierarchyData
} from "../../shared/models/dataInterfaces";
import { bindLanguage, t, type MessageKey } from "../../i18n";
import UiLayoutPrefs from "../util/uiLayoutPrefs";
import GroupModal from "../modals/groupModal";
import { confirmGroupDeletion } from "../util/groupDeletion";
import { confirmSoundDeletion } from "../util/soundDeletion";
import { fireCommand } from "../util/fireCommand";
import MSR from "../msr";
import Actions from "../util/actions";
import Utils from "../util/utils";
import KeyStateListener from "../util/keyStateListener";
import Draggable from "./draggable";
import { DragEventArgs } from "../draggableManager";

/** What a group mode is called in the interface; translated when it is shown. */
const GROUP_MODE_MESSAGES: Record<GroupMode, MessageKey> = {
	sequence: "groupMode.sequence",
	random: "groupMode.random",
	first: "groupMode.first",
	combine: "groupMode.combine",
	shuffle: "groupMode.shuffle",
};

interface ChildRowRefs {
	row: HTMLDivElement;
	nameElement: HTMLSpanElement;
	playButton: HTMLButtonElement;
	playIcon: HTMLElement;
}

/** Data carried by a ghost dragged out of a GroupRow: one of its child sounds or the
 * group itself (header drag). The ghost keeps the payload updated while it lives. */
export interface GroupDragPayload {
	playable: IBaseData;
	/** UUID of the container the item is dragged from: the owning group for child drags,
	 * unused for group drags (the PlayableList resolves the current soundboard). */
	sourceParentUuid: string;
	/** True when the group itself is dragged; group drops only reorder root groups. */
	isGroupDrag: boolean;
	/** Ctrl is held: copy instead of move. Group drags always move. */
	inCopyMode: boolean;
}

/** Drop destination resolved by GroupRow.getDropTargetAt for a dragged playable. */
export type GroupDropTarget =
	| { type: "group-append", groupUuid: string }
	| { type: "group-insert", groupUuid: string, index: number };

/** Light ghost shown while a GroupRow child or a group header is dragged. It tracks
 * Ctrl itself, so drops can switch between copy and move mid-drag. */
export class GroupDragGhost extends HTMLElement {
	public readonly payload: GroupDragPayload;
	private copyBadge!: HTMLSpanElement;
	private keyStateListener: KeyStateListener | null = null;
	private detachLanguage: (() => void) | null = null;

	constructor(payload: GroupDragPayload) {
		super();
		this.payload = payload;

		this.classList.add("group-drag-ghost");
		const icon = document.createElement("i");
		icon.innerText = payload.isGroupDrag ? "layers" : "drag_indicator";
		const name = document.createElement("span");
		name.classList.add("group-drag-ghost-name");
		name.innerText = payload.playable.name;
		this.copyBadge = document.createElement("span");
		this.copyBadge.classList.add("group-drag-ghost-copy");
		this.copyBadge.innerText = "COPY";
		this.copyBadge.hidden = true;
		this.append(icon, name, this.copyBadge);
	}

	protected connectedCallback(): void {
		this.keyStateListener = new KeyStateListener();
		this.keyStateListener.onStateChanged.addHandler(this.handleKeyStateChanged);
		this.detachLanguage = bindLanguage(() => { this.copyBadge.innerText = t("dragHint.copyBadge"); });
		this.handleKeyStateChanged();
	}

	protected disconnectedCallback(): void {
		this.detachLanguage?.();
		this.detachLanguage = null;
		this.keyStateListener?.onStateChanged.removeHandler(this.handleKeyStateChanged);
		this.keyStateListener?.finish();
		this.keyStateListener = null;
	}

	private handleKeyStateChanged = (): void => {
		// Groups are only reordered, never copied by drag.
		if (!this.payload.isGroupDrag) {
			this.payload.inCopyMode = this.keyStateListener?.isCtrlPressed ?? false;
			this.copyBadge.hidden = !this.payload.inCopyMode;
		}
	};
}

/** Drag surface used for a GroupRow child handle and the group header: mousedown on
 * buttons and the inline rename input never starts a drag, and the row can veto the
 * drag before the ghost is created. */
class GroupSurfaceDrag extends Draggable {
	constructor(
		private readonly canStart: () => boolean,
		private readonly buildPayload: () => GroupDragPayload,
	) {
		super();
		// Runs in the capture phase, so it wins over the drag start of the base class.
		this.addEventListener("mousedown", e => {
			if ((e.target as HTMLElement).closest("button, input")) e.stopImmediatePropagation();
		}, true);
		this.onDragPreStart.addHandler(e => { e.cancel = !this.canStart(); });
	}

	protected createGhost(_position: Point, _offset: Point): HTMLElement {
		return new GroupDragGhost(this.buildPayload());
	}
}

/** Expandable row representing a single group: header with mode badge, progress and
 * commands, plus the collapsible list of its children. */
export default class GroupRow extends HTMLElement {
	public group: IGroupData;
	public isPlaying: boolean;
	public isInLinkedSoundboard: boolean;
	public expanded: boolean;
	public childItems: IPlayableArgs[] = [];
	public childrenLoaded = false;

	private headerElement!: GroupSurfaceDrag;
	private toggleButton!: HTMLButtonElement;
	private toggleIcon!: HTMLElement;
	private playButton!: HTMLButtonElement;
	private nameElement!: HTMLSpanElement;
	private badgeElement!: HTMLSpanElement;
	private progressElement!: HTMLSpanElement;
	private keysElement!: HTMLSpanElement;
	private addButton!: HTMLButtonElement;
	private menuButton!: HTMLButtonElement;
	private bodyElement!: HTMLDivElement;
	private childRows = new Map<string, ChildRowRefs>();
	private childrenRequested = false;
	private bodyRendered = false;
	/** Whether the header may start a group drag (manual sort mode, set by PlayableList). */
	private groupDragEnabled = false;
	private dropLine: HTMLDivElement | null = null;
	private fileDragDepth = 0;
	private detachLanguage: (() => void) | null = null;

	private _menuRequested = new Event<{ row: GroupRow, anchor: HTMLElement }>();
	public get onMenuRequested(): ExposedEvent<{ row: GroupRow, anchor: HTMLElement }> { return this._menuRequested.expose(); }
	/** Raised once the group's own name changed through playableChanged and the header
	 * shows it: in name order the row changes place, so PlayableList re-sorts the rows. */
	private _nameChanged = new Event<void>();
	public get onNameChanged(): ExposedEvent<void> { return this._nameChanged.expose(); }

	constructor(group: IGroupData, isPlaying: boolean, isInLinkedSoundboard: boolean, initialExpanded?: boolean) {
		super();
		this.group = group;
		this.isPlaying = isPlaying;
		this.isInLinkedSoundboard = isInLinkedSoundboard;

		if (initialExpanded !== undefined) {
			this.expanded = initialExpanded;
			UiLayoutPrefs.setGroupExpanded(group.uuid, initialExpanded);
		} else {
			this.expanded = UiLayoutPrefs.isGroupExpanded(group.uuid);
		}

		this.buildHeader();
		this.buildBody();
		this.updateHeader();
	}

	protected connectedCallback(): void {
		window.events.groupProgressChanged.addHandler(this.handleGroupProgressChanged);
		window.events.playableChanged.addHandler(this.handlePlayableChanged);
		window.events.playablesAdded.addHandler(this.handlePlayablesAdded);
		window.events.playableRemoved.addHandler(this.handlePlayableRemoved);
		window.events.containerSorted.addHandler(this.handleContainerSorted);
		window.events.playing.addHandler(this.handlePlaying);
		window.events.notPlaying.addHandler(this.handleNotPlaying);

		this.addEventListener("dragenter", this.handleFileDragEnter);
		this.addEventListener("dragover", this.handleFileDragOver);
		this.addEventListener("dragleave", this.handleFileDragLeave);
		this.addEventListener("drop", this.handleFileDrop);
		MSR.instance.draggableManager.onDragStart.addHandler(this.handleManagerDragStart);
		MSR.instance.draggableManager.onDragEnd.addHandler(this.handleManagerDragEnd);

		// The names are the user's; the mode, the commands and the empty state are messages.
		this.detachLanguage = bindLanguage(() => {
			this.updateHeader();
			if (this.bodyRendered) this.renderChildren();
		});

		if (this.expanded) void this.ensureChildrenLoaded().then(() => this.updateBody());
	}

	protected disconnectedCallback(): void {
		this.detachLanguage?.();
		this.detachLanguage = null;
		window.events.groupProgressChanged.removeHandler(this.handleGroupProgressChanged);
		window.events.playableChanged.removeHandler(this.handlePlayableChanged);
		window.events.playablesAdded.removeHandler(this.handlePlayablesAdded);
		window.events.playableRemoved.removeHandler(this.handlePlayableRemoved);
		window.events.containerSorted.removeHandler(this.handleContainerSorted);
		window.events.playing.removeHandler(this.handlePlaying);
		window.events.notPlaying.removeHandler(this.handleNotPlaying);

		this.removeEventListener("dragenter", this.handleFileDragEnter);
		this.removeEventListener("dragover", this.handleFileDragOver);
		this.removeEventListener("dragleave", this.handleFileDragLeave);
		this.removeEventListener("drop", this.handleFileDrop);
		MSR.instance.draggableManager.onDragStart.removeHandler(this.handleManagerDragStart);
		MSR.instance.draggableManager.onDragEnd.removeHandler(this.handleManagerDragEnd);
	}

	/** Shows the row only when the group, one of its loaded children or anything else inside
	 * it matches the filter. `descendantNames` are the names of the direct and nested children
	 * whether or not they were loaded for display (PlayableList's name index); the loaded
	 * childItems alone are the fallback while the names are not available.
	 * Returns whether the row is visible. */
	public applyFilter(filter: string, descendantNames: readonly string[]): boolean {
		const matches = (name: string): boolean => !filter || stringContains(name, filter);
		const visible = matches(this.group.name)
			|| this.childItems.some(c => matches(c.data.name))
			|| descendantNames.some(matches);
		this.style.display = visible ? "" : "none";
		return visible;
	}

	/** Replaces the name span with an inline input. Enter or blur saves the trimmed name
	 * via editPlayable (an empty name cancels), Escape cancels without saving. */
	public beginRename(): void {
		if (this.nameElement.hidden) return; // A rename is already running.
		const originalName = this.group.name;
		const input = document.createElement("input");
		input.type = "text";
		input.classList.add("group-name-input");
		input.value = originalName;
		input.spellcheck = false;

		let settled = false;
		const finish = (save: boolean): void => {
			if (settled) return;
			settled = true;
			input.removeEventListener("keydown", onKey);
			input.removeEventListener("blur", onBlur);
			input.remove();
			this.nameElement.hidden = false;
			if (save) {
				const name = input.value.trim();
				if (name && name !== originalName) fireCommand(window.actions.editPlayable({ ...this.group, name }));
			}
		};
		const onKey = (e: KeyboardEvent): void => {
			if (e.key === "Enter") {
				e.preventDefault();
				finish(true);
			} else if (e.key === "Escape") {
				e.preventDefault();
				finish(false);
			}
		};
		const onBlur = (): void => finish(true);
		input.addEventListener("keydown", onKey);
		input.addEventListener("blur", onBlur);

		this.nameElement.hidden = true;
		this.nameElement.parentElement?.insertBefore(input, this.nameElement);
		input.focus();
		input.select();
	}

	/** Enables or disables dragging the group by its header (manual sort mode). */
	public setGroupDragEnabled(enabled: boolean): void {
		this.groupDragEnabled = enabled;
		this.classList.toggle("group-drag-enabled", enabled);
	}

	/** Resolves the drop target for a dragged playable at the given position and shows the
	 * matching highlight: appending highlights the header (also for collapsed and empty
	 * groups), inserting into the expanded body shows a drop line between the child rows.
	 * Returns null when the row cannot accept the drop (group ghosts, linked soundboard). */
	public getDropTargetAt(pos: Point, isGroupDrag: boolean): GroupDropTarget | null {
		this.clearDropHighlight();
		if (isGroupDrag || this.isInLinkedSoundboard) return null;

		const insertIndex = this.showInsertLineAt(pos);
		if (insertIndex === undefined) {
			this.headerElement.classList.add("drop-append");
			return { type: "group-append", groupUuid: this.group.uuid };
		}
		return { type: "group-insert", groupUuid: this.group.uuid, index: insertIndex };
	}

	/** Removes all drop highlights and insertion lines of this row. */
	public clearDropHighlight(): void {
		this.headerElement.classList.remove("drop-append");
		this.removeDropLine();
	}

	private getTotalCount(): number {
		return this.group.progress?.totalCount ?? this.childItems.length;
	}

	private getProgressText(): string {
		const total = this.getTotalCount();
		if (this.group.mode === "shuffle" || this.group.mode === "sequence") {
			const played = this.group.progress?.playedCount ?? 0;
			return `${played}/${total}`;
		}
		return `${total}`;
	}

	// ---

	private buildHeader(): void {
		// The header itself is the drag surface for reordering the group; the buttons and
		// the rename input stay clickable (see GroupSurfaceDrag).
		const header = new GroupSurfaceDrag(
			() => this.canStartGroupDrag(),
			() => ({
				playable: this.group,
				sourceParentUuid: "",
				isGroupDrag: true,
				inCopyMode: false,
			}),
		);
		header.classList.add("group-header");
		this.headerElement = header;

		const toggleButton = document.createElement("button");
		toggleButton.type = "button";
		toggleButton.classList.add("toggle");
		this.toggleButton = toggleButton;
		this.toggleIcon = document.createElement("i");
		this.toggleIcon.innerText = this.expanded ? "keyboard_arrow_down" : "keyboard_arrow_right";
		toggleButton.append(this.toggleIcon);
		toggleButton.addEventListener("click", e => {
			e.stopPropagation();
			void this.toggleExpanded();
		});

		this.playButton = document.createElement("button");
		this.playButton.type = "button";
		this.playButton.classList.add("play");
		const playIcon = document.createElement("i");
		playIcon.innerText = "play_arrow";
		this.playButton.append(playIcon);
		this.playButton.addEventListener("click", e => {
			e.stopPropagation();
			this.handlePlayClick();
		});

		this.nameElement = document.createElement("span");
		this.nameElement.classList.add("group-name");

		this.badgeElement = document.createElement("span");
		this.badgeElement.classList.add("group-mode-badge");

		this.progressElement = document.createElement("span");
		this.progressElement.classList.add("group-progress");

		this.keysElement = document.createElement("span");
		this.keysElement.classList.add("group-keys");

		this.addButton = document.createElement("button");
		this.addButton.type = "button";
		this.addButton.classList.add("add");
		const addIcon = document.createElement("i");
		addIcon.innerText = "add";
		this.addButton.append(addIcon);
		this.addButton.addEventListener("click", e => {
			e.stopPropagation();
			void this.handleAddClick();
		});

		this.menuButton = document.createElement("button");
		this.menuButton.type = "button";
		this.menuButton.classList.add("menu");
		const menuIcon = document.createElement("i");
		menuIcon.innerText = "more_vert";
		this.menuButton.append(menuIcon);
		this.menuButton.addEventListener("click", e => {
			e.stopPropagation();
			this._menuRequested.raise({ row: this, anchor: this.menuButton });
		});

		header.append(
			toggleButton,
			this.playButton,
			this.nameElement,
			this.badgeElement,
			this.progressElement,
			this.keysElement,
			this.addButton,
			this.menuButton
		);
		this.append(header);
	}

	private buildBody(): void {
		const body = document.createElement("div");
		body.classList.add("group-body");
		body.hidden = !this.expanded;
		this.bodyElement = body;
		this.append(body);
	}

	private buildChildRow(args: IPlayableArgs): HTMLDivElement {
		const row = document.createElement("div");
		row.classList.add("child-row");
		row.dataset.uuid = args.data.uuid;

		if (args.data.isGroup) {
			// Legacy nested group: keep it accessible without flattening the tree.
			row.classList.add("nested-group");
			const icon = document.createElement("i");
			icon.classList.add("group-icon");
			icon.innerText = "layers";
			row.append(icon);
		} else {
			const handle = new GroupSurfaceDrag(
				() => !this.isInLinkedSoundboard,
				() => ({
					playable: args.data,
					sourceParentUuid: this.group.uuid,
					isGroupDrag: false,
					inCopyMode: false, // Updated live by the ghost's key state listener.
				}),
			);
			handle.classList.add("drag-handle");
			handle.dataset.uuid = args.data.uuid;
			handle.dataset.parentUuid = this.group.uuid;
			const handleIcon = document.createElement("i");
			handleIcon.innerText = "drag_indicator";
			handle.append(handleIcon);
			row.append(handle);
		}

		const playButton = document.createElement("button");
		playButton.type = "button";
		playButton.classList.add("child-play");
		const playIcon = document.createElement("i");
		playIcon.innerText = args.isPlaying ? "stop" : "play_arrow";
		playButton.append(playIcon);
		playButton.setAttribute("aria-label", t(args.isPlaying ? "common.stop" : "common.play"));
		playButton.addEventListener("click", e => {
			e.stopPropagation();
			// Individual playback does not consume the group's turn.
			if (args.isPlaying) window.actions.stop(args.data.uuid);
			else window.actions.play(args.data.uuid);
		});

		const nameElement = document.createElement("span");
		nameElement.classList.add("child-name");
		nameElement.innerText = args.data.name;
		nameElement.title = args.data.name;

		row.append(playButton, nameElement);

		if (args.data.isGroup) {
			const editButton = document.createElement("button");
			editButton.type = "button";
			editButton.classList.add("child-edit");
			editButton.setAttribute("aria-label", t("group.edit"));
			editButton.title = t("group.edit");
			const editIcon = document.createElement("i");
			editIcon.innerText = "edit";
			editButton.append(editIcon);
			editButton.addEventListener("click", e => {
				e.stopPropagation();
				const modal = new GroupModal();
				void modal.openForEdit(args.data.uuid);
			});
			row.append(editButton);
		}

		if (!args.isInLinkedSoundboard) {
			const removeButton = document.createElement("button");
			removeButton.type = "button";
			removeButton.classList.add("child-remove");
			// The × deletes what the row holds, it does not detach it: a sound lives in one
			// place, and a nested group takes its subtree with it. The labels say so.
			const removeLabel = t(args.data.isGroup ? "group.removeChild" : "group.removeChildSound");
			removeButton.setAttribute("aria-label", removeLabel);
			removeButton.title = removeLabel;
			const removeIcon = document.createElement("i");
			removeIcon.innerText = "close";
			removeButton.append(removeIcon);
			removeButton.addEventListener("click", e => {
				e.stopPropagation();
				// A nested group's × deletes its whole subtree: it goes through the shared
				// confirmation gate. A single sound goes through its own gate, which names
				// the sound and the group it is deleted from.
				if (args.data.isGroup) void this.removeNestedGroup(args.data);
				else void this.removeChildSound(args.data);
			});
			row.append(removeButton);
		}

		row.classList.toggle("playing", args.isPlaying);
		this.childRows.set(args.data.uuid, { row, nameElement, playButton, playIcon });

		return row;
	}

	/** Deletes a nested group with its whole subtree after the shared confirmation gate;
	 * cancelling leaves everything unchanged. */
	private async removeNestedGroup(data: IBaseData): Promise<void> {
		if (!await confirmGroupDeletion(data)) return;
		fireCommand(window.actions.deletePlayable(data.uuid));
	}

	/** Deletes a child sound after the shared confirmation gate, which names the sound and
	 * the group of this row; cancelling leaves the group unchanged. */
	private async removeChildSound(data: IBaseData): Promise<void> {
		if (!await confirmSoundDeletion(data, this.group.name)) return;
		fireCommand(window.actions.deletePlayable(data.uuid));
	}

	private renderChildren(): void {
		this.childRows.clear();
		this.bodyElement.replaceChildren();
		this.dropLine = null;
		if (this.childItems.length === 0) {
			const empty = document.createElement("span");
			empty.classList.add("group-empty");
			empty.innerText = t("group.empty");
			this.bodyElement.append(empty);
			return;
		}
		for (const args of this.childItems) {
			this.bodyElement.append(this.buildChildRow(args));
		}
		// The rows are new: the ones gone through in a Shuffle cycle are marked on them.
		this.updatePlayedMarks();
	}

	private updateHeader(): void {
		this.nameElement.innerText = this.group.name;
		this.nameElement.title = this.group.name;
		this.badgeElement.innerText = `[${t(GROUP_MODE_MESSAGES[this.group.mode])}]`;
		this.keysElement.innerText = Keys.toKeyString(this.group.keys);
		this.keysElement.hidden = this.group.keys.length === 0;
		this.addButton.hidden = this.isInLinkedSoundboard;
		this.addButton.title = t("group.addFiles");
		this.addButton.setAttribute("aria-label", t("group.addFiles"));
		this.menuButton.title = t("group.actions");
		this.menuButton.setAttribute("aria-label", t("group.actions"));
		this.toggleButton.setAttribute("aria-label", t("group.toggle"));
		this.playButton.setAttribute("aria-label", t("group.play"));
		this.headerElement.classList.toggle("playing", this.isPlaying);
		this.updateProgress();
	}

	private updateProgress(): void {
		this.progressElement.innerText = this.getProgressText();
		this.playButton.disabled = this.getTotalCount() === 0;
		this.updatePlayedMarks();
	}

	private updatePlayedMarks(): void {
		const played = this.group.mode === "shuffle" ? this.group.progress?.playedChildUuids ?? [] : [];
		for (const [uuid, refs] of this.childRows) {
			refs.row.classList.toggle("played", played.includes(uuid));
		}
	}

	private setExpanded(expanded: boolean): void {
		this.expanded = expanded;
		UiLayoutPrefs.setGroupExpanded(this.group.uuid, expanded);
		this.toggleIcon.innerText = expanded ? "keyboard_arrow_down" : "keyboard_arrow_right";
		this.bodyElement.hidden = !expanded;
	}

	private async toggleExpanded(): Promise<void> {
		this.setExpanded(!this.expanded);
		await this.ensureChildrenLoaded();
		this.updateBody();
	}

	/** Loads the child list once; safe to call while collapsed (nothing is rendered).
	 * Public because appending a drop to a group needs the real child count. */
	public async ensureChildrenLoaded(): Promise<void> {
		if (this.childrenLoaded || this.childrenRequested) return;
		this.childrenRequested = true;
		this.childItems = await window.actions.getContainerItems(this.group.uuid);
		this.childrenLoaded = true;
	}

	private updateBody(): void {
		if (this.expanded && this.childrenLoaded && !this.bodyRendered) {
			this.renderChildren();
			this.bodyRendered = true;
		}
		this.bodyElement.hidden = !this.expanded;
	}

	private rerenderIfVisible(): void {
		this.updateProgress();
		if (this.bodyRendered) this.renderChildren();
	}

	private setChildPlaying(uuid: string, playing: boolean): void {
		const child = this.childItems.find(c => c.data.uuid === uuid);
		if (child) child.isPlaying = playing;
		const refs = this.childRows.get(uuid);
		if (refs) {
			refs.row.classList.toggle("playing", playing);
			refs.playIcon.innerText = playing ? "stop" : "play_arrow";
			refs.playButton.setAttribute("aria-label", t(playing ? "common.stop" : "common.play"));
		}
	}

	private handlePlayClick(): void {
		// Empty groups must not throw or interrupt other audio.
		if (this.getTotalCount() === 0) return;
		window.actions.play(this.group.uuid);
	}

	private async handleAddClick(): Promise<void> {
		if (this.isInLinkedSoundboard) return;
		const paths = await window.actions.browseSounds();
		if (paths.length === 0) return;
		const sounds = await window.actions.getSoundDataFromPaths(paths);
		if (sounds.length === 0) return;
		await window.actions.addSounds(sounds, this.group.uuid, false);
	}

	// Drag and drop

	private canStartGroupDrag(): boolean {
		// nameElement is hidden while the inline rename input is active.
		return this.groupDragEnabled && !this.isInLinkedSoundboard && !this.nameElement.hidden;
	}

	/** Rendered, visible child rows of the expanded body. */
	private getRenderedChildRows(): HTMLDivElement[] {
		return Array.from(this.bodyElement.querySelectorAll<HTMLDivElement>(":scope > .child-row"))
			.filter(row => row.style.display !== "none");
	}

	/** Shows the insertion line between the rendered child rows for the given position and
	 * returns the backend child index to insert at, or undefined when the position does not
	 * address a row slot (header, collapsed or empty group) and a drop should append. */
	private showInsertLineAt(pos: Point): number | undefined {
		const rows = this.getRenderedChildRows();
		const overBody = document.elementsFromPoint(pos.x, pos.y).includes(this.bodyElement);
		if (!this.expanded || !overBody || rows.length === 0) {
			this.removeDropLine();
			return undefined;
		}

		let beforeRow: HTMLDivElement | null = null;
		for (const row of rows) {
			const rect = row.getBoundingClientRect();
			if (pos.y < rect.top + rect.height / 2) {
				beforeRow = row;
				break;
			}
		}

		let index = this.childItems.length;
		if (beforeRow) {
			const found = this.childItems.findIndex(c => c.data.uuid === beforeRow!.dataset.uuid);
			if (found >= 0) index = found;
		}
		this.bodyElement.insertBefore(this.getDropLine(), beforeRow);
		return index;
	}

	private getDropLine(): HTMLDivElement {
		if (!this.dropLine || !this.dropLine.isConnected) {
			this.dropLine = document.createElement("div");
			this.dropLine.classList.add("drop-line");
		}
		return this.dropLine;
	}

	private removeDropLine(): void {
		this.dropLine?.remove();
	}

	// Files dragged from disk

	private canAcceptFileDrop(): boolean {
		return !this.isInLinkedSoundboard && !MSR.instance.modalManager.hasOpenModal;
	}

	private handleFileDragEnter = (e: DragEvent): void => {
		e.preventDefault();
		if (!this.canAcceptFileDrop()) return;
		this.fileDragDepth++;
		if (this.fileDragDepth === 1) this.classList.add("file-drop-target");
	};

	private handleFileDragOver = (e: DragEvent): void => {
		e.preventDefault();
		if (!this.canAcceptFileDrop() || this.fileDragDepth === 0) return;
		if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
		this.showInsertLineAt({ x: e.clientX, y: e.clientY });
	};

	private handleFileDragLeave = (e: DragEvent): void => {
		e.preventDefault();
		if (!this.canAcceptFileDrop()) return;
		this.fileDragDepth--;
		if (this.fileDragDepth <= 0) {
			this.fileDragDepth = 0;
			this.classList.remove("file-drop-target");
			this.clearDropHighlight();
		}
	};

	private handleFileDrop = (e: DragEvent): void => {
		e.preventDefault();
		this.fileDragDepth = 0;
		this.classList.remove("file-drop-target");
		// A position over the rows inserts there, everything else appends (no index).
		const insertIndex = this.showInsertLineAt({ x: e.clientX, y: e.clientY });
		this.clearDropHighlight();
		if (!this.canAcceptFileDrop()) return;
		void this.addDroppedFiles(e, insertIndex);
	};

	private async addDroppedFiles(e: DragEvent, insertIndex: number | undefined): Promise<void> {
		const paths = await Utils.getValidSoundPaths(e);
		if (!paths || paths.length === 0) return;
		await Actions.addSounds(paths, this.group.uuid, insertIndex);
	}

	// Source dimming while the row's own content is dragged

	private handleManagerDragStart = (e: DragEventArgs): void => {
		if (!(e.ghost instanceof GroupDragGhost)) return;
		const payload = e.ghost.payload;
		if (payload.isGroupDrag) {
			if (payload.playable.uuid === this.group.uuid) this.classList.add("drag-source");
		} else {
			this.childRows.get(payload.playable.uuid)?.row.classList.add("drag-source");
		}
	};

	private handleManagerDragEnd = (): void => {
		this.classList.remove("drag-source");
		for (const refs of this.childRows.values()) refs.row.classList.remove("drag-source");
	};

	// Handlers

	private handleGroupProgressChanged = (progress: IGroupProgressView): void => {
		if (progress.groupUuid !== this.group.uuid) return;
		this.group.progress = progress;
		this.updateProgress();
	};

	private handlePlayableChanged = (playable: IBaseData): void => {
		if (playable.uuid === this.group.uuid) {
			const asGroup = playable as Partial<IGroupData>;
			const nameChanged = playable.name !== this.group.name;
			this.group = {
				...this.group,
				...asGroup,
				mode: asGroup.mode ?? this.group.mode,
				busyPolicy: asGroup.busyPolicy ?? this.group.busyPolicy,
				// Progress arrives through groupProgressChanged events: the editable
				// payload can carry a stale snapshot from when the editor was opened.
				progress: this.group.progress,
			};
			this.updateHeader();
			if (nameChanged) this._nameChanged.raise();
			return;
		}

		const child = this.childItems.find(c => c.data.uuid === playable.uuid);
		if (!child) return;
		const wasGroup = child.data.isGroup;
		child.data = playable;
		const refs = this.childRows.get(playable.uuid);
		if (refs) {
			refs.nameElement.innerText = playable.name;
			refs.nameElement.title = playable.name;
		}
		if (wasGroup !== playable.isGroup) this.rerenderIfVisible();
	};

	private handlePlayablesAdded = (e: PlayablesAddedArgs): void => {
		if (e.parentUuid !== this.group.uuid || !this.childrenLoaded) return;
		let index = e.index;
		for (const added of e.playables) {
			const args: IPlayableArgs = {
				data: added.playable,
				isPlaying: added.isPlaying,
				isInLinkedSoundboard: this.isInLinkedSoundboard,
			};
			const existing = this.childItems.findIndex(c => c.data.uuid === added.playable.uuid);
			if (existing >= 0) {
				this.childItems[existing] = args;
			} else if (index === undefined) {
				this.childItems.push(args);
			} else {
				this.childItems.splice(Math.min(index, this.childItems.length), 0, args);
				index += 1;
			}
		}
		this.rerenderIfVisible();
	};

	private handlePlayableRemoved = (playable: IBaseData): void => {
		if (!this.childrenLoaded) return;
		const index = this.childItems.findIndex(c => c.data.uuid === playable.uuid);
		if (index < 0) return;
		this.childItems.splice(index, 1);
		this.rerenderIfVisible();
	};

	private handleContainerSorted = (e: ContainerSortedArgs): void => {
		if (e.containerUuid !== this.group.uuid || !this.childrenLoaded) return;
		this.childItems.sort((a, b) => e.itemsUuids.indexOf(a.data.uuid) - e.itemsUuids.indexOf(b.data.uuid));
		if (this.bodyRendered) this.renderChildren();
	};

	private handlePlaying = (h: UuidHierarchyData): void => {
		if (h.includes(this.group.uuid)) {
			this.isPlaying = true;
			this.headerElement.classList.add("playing");
		}
		for (const child of this.childItems) {
			if (h.includes(child.data.uuid)) this.setChildPlaying(child.data.uuid, true);
		}
	};

	private handleNotPlaying = (h: UuidHierarchyData): void => {
		if (h.includes(this.group.uuid)) {
			this.isPlaying = false;
			this.headerElement.classList.remove("playing");
		}
		for (const child of this.childItems) {
			if (h.includes(child.data.uuid)) this.setChildPlaying(child.data.uuid, false);
		}
	};
}

// Unregistered HTMLElement subclasses throw "Illegal constructor" on new: GroupRow builds
// its GroupSurfaceDrag header even for a collapsed empty group. The ghost tag must match
// the selectors in GroupRow.css.
customElements.define("ms-groupsurfacedrag", GroupSurfaceDrag);
customElements.define("ms-groupdrag-ghost", GroupDragGhost);
