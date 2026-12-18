import { bindLanguage, t } from "../../i18n";
import { ContainerSortedArgs, IPlayableArgs, PlayablesAddedArgs, Point } from "../../shared/interfaces";
import { Event, ExposedEvent } from "../../shared/events";
import { IBaseData, IGroupData, ISoundboardData } from "../../shared/models/dataInterfaces";
import GroupModal from "../modals/groupModal";
import type { DragEventArgs } from "../draggableManager";
import MSR from "../msr";
import { confirmGroupDeletion, confirmGroupUngroup } from "../util/groupDeletion";
import { fireCommand } from "../util/fireCommand";
import UiLayoutPrefs from "../util/uiLayoutPrefs";
import PlayableNameIndex from "../util/playableNameIndex";
import GroupRow, { GroupDragGhost, GroupDropTarget } from "./groupRow";
import PlayableContainer, { DragGhostLike } from "./playableContainer";
import PlayableItem from "./playableItem";

type GroupsSortMode = "manual" | "name";

/** A header command whose tooltip is a message: translated again when the language changes. */
interface TitledButton {
	button: HTMLButtonElement;
	text: () => string;
}

/** Adapts a GroupDragGhost to the plain shape accepted by the sounds grid. */
function ghostLike(item: GroupDragGhost): DragGhostLike {
	return { playable: item.payload.playable, inCopyMode: item.payload.inCopyMode };
}

function ghostLikePlayableUuid(item: PlayableItem | GroupDragGhost): string {
	return item instanceof GroupDragGhost ? item.payload.playable.uuid : item.playable.uuid;
}

/**
 * Vertical split of the current soundboard into two sections: the grid of single sounds
 * on the top and the full-width list of GroupRows on the bottom, with a draggable
 * separator between them. Section heights, collapse states and the group sort mode are
 * persisted per soundboard in UiLayoutPrefs.
 *
 * Under the list of groups sits the command that opens the settings, on their own tab.
 */
export default class PlayableList extends HTMLElement {
	private containerElement?: PlayableContainer;
	private currentFilter: string = "";
	private currentSoundboard?: ISoundboardData;
	private dragStartSoundboardUuid: string | null = null;

	// Sounds section
	private soundsSection!: HTMLDivElement;
	private soundsCollapseIcon!: HTMLElement;
	private soundsTitleSpan!: HTMLSpanElement;
	private soundsAddButton!: HTMLButtonElement;
	private soundsBodyElement!: HTMLDivElement;

	// Separator
	private separatorElement!: HTMLDivElement;

	// Groups section
	private groupsSection!: HTMLDivElement;
	private groupsCollapseIcon!: HTMLElement;
	private groupsTitleSpan!: HTMLSpanElement;
	private groupsSortButton!: HTMLButtonElement;
	private groupsSortIcon!: HTMLElement;
	private groupsAddButton!: HTMLButtonElement;
	private groupsListElement!: HTMLDivElement;
	private groupsEmptySpan!: HTMLSpanElement;
	private settingsButtonElement!: HTMLButtonElement;
	private settingsButtonLabel!: HTMLSpanElement;

	private groupRows: GroupRow[] = [];
	/** Names of everything in the soundboard: a group is found by what it contains, whether
	 * or not its row ever loaded its children. */
	private nameIndex = new PlayableNameIndex();
	/** Identifies the latest name index load: a slower load of a previous soundboard
	 * must not overwrite a newer one. */
	private nameIndexLoad = 0;
	/** Identifies the latest soundboard item load: stale responses for an older selection or the
	 * same soundboard after A -> B -> A must not overwrite newer state. */
	private loadGeneration = 0;
	private pendingSoundboardUuid: string | null = null;
	private draftRow: HTMLDivElement | null = null;
	private draftInput: HTMLInputElement | null = null;
	private groupMenuElement: HTMLDivElement | null = null;
	private groupInsertLine: HTMLDivElement | null = null;
	private splitRatio = 0.5;
	private soundsCollapsed = false;
	private groupsCollapsed = false;
	private groupsSortMode: GroupsSortMode = "manual";
	private initialized = false;
	private readonly titledButtons: TitledButton[] = [];
	private detachLanguage: (() => void) | null = null;

	private _onItemDragStart = new Event<void>();
	public get onItemDragStart(): ExposedEvent<void> { return this._onItemDragStart.expose(); }

	private _onSettingsRequested = new Event<void>();
	/** Raised by the command under the list of groups: the settings open on their own tab. */
	public get onSettingsRequested(): ExposedEvent<void> { return this._onSettingsRequested.expose(); }

	/** The command under the list of groups that opens the settings. */
	public get settingsButton(): HTMLButtonElement {
		return this.settingsButtonElement;
	}

	protected connectedCallback(): void {
		if (this.initialized) return;
		this.initialized = true;
		this.buildLayout();

		window.events.currentSoundboardChanged.addHandler(this.handleCurrentSoundboardChanged);
		window.events.soundboardRemoved.addHandler(this.handleSoundboardRemoved);
		window.events.playablesAdded.addHandler(this.handlePlayablesAdded);
		window.events.playableChanged.addHandler(this.handlePlayableChanged);
		window.events.playableRemoved.addHandler(this.handlePlayableRemoved);
		window.events.containerSorted.addHandler(this.handleContainerSorted);

		MSR.instance.draggableManager.onDragStart.addHandler(this.handleDragStart);

		// Titles, counters and empty states are messages: they follow the language.
		this.detachLanguage = bindLanguage(() => {
			for (const { button, text } of this.titledButtons) button.title = text();
			this.updateCounters();
			this.updateGroupsEmptyMessage();
		});
	}

	protected disconnectedCallback(): void {
		this.detachLanguage?.();
		this.detachLanguage = null;
		window.events.currentSoundboardChanged.removeHandler(this.handleCurrentSoundboardChanged);
		window.events.soundboardRemoved.removeHandler(this.handleSoundboardRemoved);
		window.events.playablesAdded.removeHandler(this.handlePlayablesAdded);
		window.events.playableChanged.removeHandler(this.handlePlayableChanged);
		window.events.playableRemoved.removeHandler(this.handlePlayableRemoved);
		window.events.containerSorted.removeHandler(this.handleContainerSorted);
		MSR.instance.draggableManager.onDragStart.removeHandler(this.handleDragStart);
	}

	/** Marks `uuid` as the active selection and invalidates any earlier in-flight item loads. */
	beginSelection(uuid: string): number {
		this.loadGeneration += 1;
		this.pendingSoundboardUuid = uuid;
		return this.loadGeneration;
	}

	/** Whether `generation` and `uuid` still match the latest soundboard selection. */
	isCurrentSelection(generation: number, uuid: string): boolean {
		return generation === this.loadGeneration && this.pendingSoundboardUuid === uuid;
	}

	private handleSoundboardRemoved = (sb: ISoundboardData): void => {
		if (this.pendingSoundboardUuid === sb.uuid) {
			this.loadGeneration += 1;
			this.pendingSoundboardUuid = null;
		}
	};

	private handleCurrentSoundboardChanged = async (sb: ISoundboardData): Promise<void> => {
		const generation = this.beginSelection(sb.uuid);
		let items: IPlayableArgs[];
		try {
			items = await window.actions.getContainerItems(sb.uuid);
		} catch {
			return;
		}
		if (!this.isCurrentSelection(generation, sb.uuid)) return;
		this.loadItems(items, sb);
	};

	private handleDragStart = (e: DragEventArgs): void => {
		if (!(e.ghost instanceof PlayableItem) || !this.currentSoundboard) return;
		e.ghost.canRemoveFromCurrentLocation = this.currentSoundboard.linkedFolder === null;
		this.dragStartSoundboardUuid = this.currentSoundboard.uuid;
		this._onItemDragStart.raise();
	};

	/** Registers a header command and what its tooltip says. */
	private titleOf(button: HTMLButtonElement, text: () => string): void {
		this.titledButtons.push({ button, text });
		button.title = text();
	}

	loadItems(playables: IPlayableArgs[], soundboard: ISoundboardData): void {
		this.loadGeneration += 1;
		this.pendingSoundboardUuid = soundboard.uuid;
		this.currentSoundboard = soundboard;
		this.removeGroupDraft();
		this.restoreLayoutPrefs();

		const container = this.getContainer(soundboard.uuid, this.currentFilter);
		container.allowFileImport = soundboard.linkedFolder === null;
		// The container receives the full list: it skips groups for display via itemPredicate,
		// but keeps them in its backend order for index translations.
		container.loadItems(playables);

		this.rebuildGroupRows(playables.filter(p => p.data.isGroup));
		// The names arrive asynchronously: the rows are filtered again when they do.
		this.loadNameIndex();

		this.soundsAddButton.hidden = soundboard.linkedFolder !== null;
		this.groupsAddButton.hidden = soundboard.linkedFolder !== null;
		this.updateCounters();
	}

	filter(filter: string): void {
		this.currentFilter = filter;
		if (this.containerElement) this.containerElement.filter = filter;
		this.applyGroupFilter();
	}

	dragItem(pos: Point, item: PlayableItem | GroupDragGhost): void {
		const sb = this.currentSoundboard;
		if (!sb) return;
		const isGroupDrag = item instanceof GroupDragGhost && item.payload.isGroupDrag;
		const rowAtPoint = this.getGroupRowAtPoint(pos);

		if (isGroupDrag) {
			// A group is never dropped into another group or into the sounds grid.
			this.containerElement?.dragItemOutside();
			this.clearGroupHighlights();
			// The line is updated over rows too: dropping on a row inserts before or
			// after it, so the indicator must show that spot as well.
			this.updateGroupInsertLine(pos);
			return;
		}

		if (item instanceof PlayableItem) {
			item.canAddToNewLocation = sb.linkedFolder === null;
			item.isMovingToNewLocation = sb.uuid !== this.dragStartSoundboardUuid;
			item.newLocationName = sb.name;
		}

		if (rowAtPoint && sb.linkedFolder === null) {
			// The sound is routed into the hovered group instead of the grid.
			this.containerElement?.dragItemOutside();
			this.clearGroupInsertLine();
			this.clearGroupHighlights(rowAtPoint);
			rowAtPoint.getDropTargetAt(pos, false);
			return;
		}

		this.clearGroupHighlights();
		this.clearGroupInsertLine();
		if (item instanceof PlayableItem) this.containerElement?.dragItem(pos, item);
		else this.containerElement?.dragItem(pos, ghostLike(item));
	}

	dragItemOutside(): void {
		this.containerElement?.dragItemOutside();
		this.clearGroupHighlights();
		this.clearGroupInsertLine();
	}

	dropItem(pos: Point, item: PlayableItem | GroupDragGhost): void {
		const sb = this.currentSoundboard;
		this.clearGroupHighlights();
		this.clearGroupInsertLine();
		if (!sb) return;

		if (item instanceof GroupDragGhost && item.payload.isGroupDrag) {
			this.dropGroup(item.payload.playable.uuid, pos);
			return;
		}

		const rowAtPoint = this.getGroupRowAtPoint(pos);
		if (rowAtPoint && sb.linkedFolder === null) {
			const target = rowAtPoint.getDropTargetAt(pos, false);
			this.clearGroupHighlights();
			if (target) void this.dropSoundIntoGroup(target, item);
			return;
		}

		if (item instanceof PlayableItem) this.containerElement?.dropItem(pos, item);
		else this.containerElement?.dropItem(pos, ghostLike(item));
	}

	// Drop execution

	/** Moves the dragged group to the spot under the drop position: the visible neighbour
	 * row is resolved into a full backend index by UUID, compensating the sounds between the
	 * groups and the removal of the source. Groups are moved, never copied. */
	private dropGroup(groupUuid: string, pos: Point): void {
		const sb = this.currentSoundboard;
		const container = this.containerElement;
		if (!sb || !container || !this.isGroupDropAllowed(pos)) return;

		// Anchor on the visible neighbour's UUID: groups hidden by the filter keep their
		// place in the backend order, so the index must not be derived from visible rows.
		const anchorRow = this.getGroupInsertAnchor(pos);
		const backendIndex = anchorRow
			? container.backendIndexOf(anchorRow.group.uuid)
			: container.backendOrderLength;
		const sourceBackendIndex = container.backendIndexOf(groupUuid);
		// moveChild removes the source before inserting: targets after it shift down by one.
		const targetIndex = sourceBackendIndex >= 0 && sourceBackendIndex < backendIndex
			? backendIndex - 1
			: backendIndex;
		fireCommand(window.actions.copyOrMovePlayable(groupUuid, sb.uuid, true, targetIndex));
	}

	/** Drops a sound (grid item or a GroupRow child) into the target group. */
	private async dropSoundIntoGroup(target: GroupDropTarget, item: PlayableItem | GroupDragGhost): Promise<void> {
		const row = this.groupRows.find(r => r.group.uuid === target.groupUuid);
		if (!row) return;
		const uuid = ghostLikePlayableUuid(item);
		const move = !(item instanceof GroupDragGhost ? item.payload.inCopyMode : item.inCopyMode);
		const sourceParentUuid = item instanceof GroupDragGhost
			? item.payload.sourceParentUuid
			: this.containerElement?.parentUuid ?? "";

		// Appends need the real child count, even for groups that were never expanded.
		await row.ensureChildrenLoaded();
		let index = target.type === "group-insert" ? target.index : row.childItems.length;

		if (move && sourceParentUuid === target.groupUuid) {
			// Moving within the same group removes the source first, so targets after
			// it shift down by one.
			const sourceIndex = row.childItems.findIndex(c => c.data.uuid === uuid);
			if (sourceIndex >= 0 && sourceIndex < index) index -= 1;
		}

		fireCommand(window.actions.copyOrMovePlayable(uuid, target.groupUuid, move, index));
	}

	// Group drag-and-drop helpers

	/** The GroupRow under the position, or null when the point is not over a group. */
	private getGroupRowAtPoint(pos: Point): GroupRow | null {
		const row = document.elementsFromPoint(pos.x, pos.y)
			.find((el): el is GroupRow => el instanceof GroupRow);
		return row && this.groupRows.includes(row) ? row : null;
	}

	private clearGroupHighlights(except?: GroupRow): void {
		for (const row of this.groupRows) {
			if (row !== except) row.clearDropHighlight();
		}
	}

	/** Rows currently shown in the groups list (filter may hide some of them). */
	private getVisibleGroupRows(): GroupRow[] {
		return this.groupRows.filter(row => row.style.display !== "none");
	}

	/** Whether a group drop is allowed at the given position: manual sort mode, editable
	 * soundboard and both coordinates inside the groups section. */
	private isGroupDropAllowed(pos: Point): boolean {
		const sb = this.currentSoundboard;
		if (!sb || this.groupsSortMode !== "manual" || sb.linkedFolder !== null) return false;
		const sectionRect = this.groupsSection.getBoundingClientRect();
		return pos.y >= sectionRect.top && pos.y <= sectionRect.bottom
			&& pos.x >= sectionRect.left && pos.x <= sectionRect.right;
	}

	/** The visible row a drop at the given position would insert before (above its vertical
	 * midpoint), or null for append-at-end. Shared by the insert-line indicator and the
	 * actual drop, so both always address the same spot. */
	private getGroupInsertAnchor(pos: Point): GroupRow | null {
		for (const row of this.getVisibleGroupRows()) {
			const rect = row.getBoundingClientRect();
			if (pos.y < rect.top + rect.height / 2) return row;
		}
		return null;
	}

	/** Shows the insertion line between the group rows for the given position
	 * (manual sort mode and outside the sounds grid only). */
	private updateGroupInsertLine(pos: Point): void {
		if (!this.isGroupDropAllowed(pos)) {
			this.clearGroupInsertLine();
			return;
		}

		const beforeRow = this.getGroupInsertAnchor(pos);
		const line = this.getGroupInsertLine();
		if (beforeRow) this.groupsListElement.insertBefore(line, beforeRow);
		else this.groupsListElement.append(line);
	}

	private getGroupInsertLine(): HTMLDivElement {
		if (!this.groupInsertLine || !this.groupInsertLine.isConnected) {
			this.groupInsertLine = document.createElement("div");
			this.groupInsertLine.classList.add("drop-line");
		}
		return this.groupInsertLine;
	}

	private clearGroupInsertLine(): void {
		this.groupInsertLine?.remove();
	}

	/** Enables header drags only while the manual group order is active and editable. */
	private applyGroupDragFlag(row: GroupRow): void {
		row.setGroupDragEnabled(
			this.groupsSortMode === "manual" && this.currentSoundboard?.linkedFolder === null
		);
	}

	// ---

	/** Creates the static two-section layout: sounds grid, separator, groups list. */
	private buildLayout(): void {
		// Sounds section: collapse arrow, icon, counter title, sort and add commands.
		this.soundsSection = this.createSection("sounds-section");

		const soundsHeader = document.createElement("div");
		soundsHeader.classList.add("section-header");

		const soundsCollapse = this.addHeaderButton(soundsHeader, "keyboard_arrow_down",
			() => t("sounds.collapse"),
			() => {
				this.setSoundsCollapsed(!this.soundsCollapsed);
				if (this.currentSoundboard) UiLayoutPrefs.setSoundsCollapsed(this.currentSoundboard.uuid, this.soundsCollapsed);
			});
		this.soundsCollapseIcon = soundsCollapse.icon;

		const soundsIcon = document.createElement("i");
		soundsIcon.classList.add("section-icon");
		soundsIcon.innerText = "music_note";

		this.soundsTitleSpan = document.createElement("span");
		this.soundsTitleSpan.classList.add("section-title");
		soundsHeader.append(soundsIcon, this.soundsTitleSpan);

		this.addHeaderButton(soundsHeader, "swap_vert", () => t("sounds.sort"), () => {
			if (this.currentSoundboard) void window.actions.sortSoundboard(this.currentSoundboard.uuid);
		});

		this.soundsAddButton = this.addHeaderButton(soundsHeader, "add", () => t("sounds.add"),
			() => void this.addSoundsToCurrentSoundboard()).button;

		this.soundsBodyElement = document.createElement("div");
		this.soundsBodyElement.classList.add("section-body", "sounds-body");

		this.soundsSection.append(soundsHeader, this.soundsBodyElement);

		// Separator: dragging it by Y redistributes the heights of the two sections.
		this.separatorElement = document.createElement("div");
		this.separatorElement.classList.add("section-separator");
		this.separatorElement.addEventListener("mousedown", e => this.handleSeparatorMouseDown(e));

		// Groups section: collapse arrow, icon, counter title, sort mode toggle and creation command.
		this.groupsSection = this.createSection("groups-section");

		const groupsHeader = document.createElement("div");
		groupsHeader.classList.add("section-header");

		const groupsCollapse = this.addHeaderButton(groupsHeader, "keyboard_arrow_down",
			() => t("groups.collapse"),
			() => {
				this.setGroupsCollapsed(!this.groupsCollapsed);
				if (this.currentSoundboard) UiLayoutPrefs.setGroupsCollapsed(this.currentSoundboard.uuid, this.groupsCollapsed);
			});
		this.groupsCollapseIcon = groupsCollapse.icon;

		const groupsIcon = document.createElement("i");
		groupsIcon.classList.add("section-icon");
		groupsIcon.innerText = "layers";

		this.groupsTitleSpan = document.createElement("span");
		this.groupsTitleSpan.classList.add("section-title");
		groupsHeader.append(groupsIcon, this.groupsTitleSpan);

		const groupsSort = this.addHeaderButton(groupsHeader, "drag_indicator", () => this.groupsSortTitle(),
			() => this.toggleGroupsSortMode());
		this.groupsSortButton = groupsSort.button;
		this.groupsSortIcon = groupsSort.icon;
		this.updateGroupsSortButton();

		this.groupsAddButton = this.addHeaderButton(groupsHeader, "add", () => t("groups.create"),
			() => this.handleGroupCreateClick()).button;

		this.groupsListElement = document.createElement("div");
		this.groupsListElement.classList.add("groups-list");

		this.groupsEmptySpan = document.createElement("span");
		this.groupsEmptySpan.classList.add("groups-empty");
		this.groupsEmptySpan.innerText = t("groups.empty");

		const groupsBody = document.createElement("div");
		groupsBody.classList.add("section-body", "groups-body");
		groupsBody.append(this.groupsListElement, this.groupsEmptySpan);

		this.groupsSection.append(groupsHeader, groupsBody);

		this.append(this.soundsSection, this.separatorElement, this.groupsSection);
	}

	private createSection(sectionClass: string): HTMLDivElement {
		const section = document.createElement("div");
		section.classList.add("list-section", sectionClass);
		return section;
	}

	/** Appends a header command button with the given icon and returns both,
	 * so callers can toggle the button or update the icon later. */
	private addHeaderButton(header: HTMLDivElement, iconName: string, title: () => string, onClick: () => void): { button: HTMLButtonElement, icon: HTMLElement } {
		const button = document.createElement("button");
		button.type = "button";
		const icon = document.createElement("i");
		icon.innerText = iconName;
		button.append(icon);
		this.titleOf(button, title);
		button.addEventListener("click", onClick);
		header.append(button);
		return { button, icon };
	}

	private async addSoundsToCurrentSoundboard(): Promise<void> {
		const sb = this.currentSoundboard;
		if (!sb || sb.linkedFolder !== null) return;
		const paths = await window.actions.browseSounds();
		if (paths.length === 0) return;
		const sounds = await window.actions.getSoundDataFromPaths(paths);
		if (sounds.length === 0) return;
		await window.actions.addSounds(sounds, sb.uuid, false);
	}

	private setSoundsCollapsed(collapsed: boolean): void {
		this.soundsCollapsed = collapsed;
		this.soundsCollapseIcon.innerText = collapsed ? "keyboard_arrow_right" : "keyboard_arrow_down";
		this.soundsSection.classList.toggle("collapsed", collapsed);
		this.applySplitRatio();
	}

	private setGroupsCollapsed(collapsed: boolean): void {
		this.groupsCollapsed = collapsed;
		this.groupsCollapseIcon.innerText = collapsed ? "keyboard_arrow_right" : "keyboard_arrow_down";
		this.groupsSection.classList.toggle("collapsed", collapsed);
		this.applySplitRatio();
	}

	private toggleGroupsSortMode(): void {
		this.groupsSortMode = this.groupsSortMode === "manual" ? "name" : "manual";
		if (this.currentSoundboard) UiLayoutPrefs.setGroupsSortMode(this.currentSoundboard.uuid, this.groupsSortMode);
		this.updateGroupsSortButton();
		for (const row of this.groupRows) this.applyGroupDragFlag(row);
		this.updateGroupsOrder();
	}

	private groupsSortTitle(): string {
		return this.groupsSortMode === "name" ? t("groups.sortMode.name") : t("groups.sortMode.manual");
	}

	private updateGroupsSortButton(): void {
		this.groupsSortIcon.innerText = this.groupsSortMode === "name" ? "sort_by_alpha" : "drag_indicator";
		this.groupsSortButton.title = this.groupsSortTitle();
	}

	/** Distributes the free space between the sections; collapsed sections keep only their header.
	 * The CSS min-heights guarantee that both headers stay visible at any ratio. */
	private applySplitRatio(): void {
		if (this.soundsCollapsed && !this.groupsCollapsed) {
			this.soundsSection.style.flex = "0 0 auto";
			this.groupsSection.style.flex = "1 1 0px";
		} else if (!this.soundsCollapsed && this.groupsCollapsed) {
			this.soundsSection.style.flex = "1 1 0px";
			this.groupsSection.style.flex = "0 0 auto";
		} else if (this.soundsCollapsed && this.groupsCollapsed) {
			this.soundsSection.style.flex = "0 0 auto";
			this.groupsSection.style.flex = "0 0 auto";
		} else {
			this.soundsSection.style.flex = `${this.splitRatio} 1 0px`;
			this.groupsSection.style.flex = `${1 - this.splitRatio} 1 0px`;
		}
	}

	private handleSeparatorMouseDown(e: MouseEvent): void {
		if (e.button !== 0) return;
		e.preventDefault();
		this.separatorElement.classList.add("dragging");

		const onMove = (ev: MouseEvent): void => {
			const rect = this.getBoundingClientRect();
			const style = window.getComputedStyle(this);
			const paddingTop = parseFloat(style.paddingTop) || 0;
			const paddingBottom = parseFloat(style.paddingBottom) || 0;
			const innerTop = rect.top + paddingTop;
			// The separator itself does not take part in the split.
			const innerHeight = rect.height - paddingTop - paddingBottom - this.separatorElement.offsetHeight;
			if (innerHeight <= 0) return;
			this.splitRatio = Math.min(1, Math.max(0, (ev.clientY - innerTop) / innerHeight));
			this.applySplitRatio();
		};
		const onUp = (): void => {
			this.separatorElement.classList.remove("dragging");
			window.removeEventListener("mousemove", onMove);
			window.removeEventListener("mouseup", onUp);
			if (this.currentSoundboard) UiLayoutPrefs.setSplitRatio(this.currentSoundboard.uuid, this.splitRatio);
		};
		window.addEventListener("mousemove", onMove);
		window.addEventListener("mouseup", onUp);
	}

	private restoreLayoutPrefs(): void {
		const uuid = this.currentSoundboard?.uuid;
		if (!uuid) return;
		this.splitRatio = UiLayoutPrefs.getSplitRatio(uuid);
		this.groupsSortMode = UiLayoutPrefs.getGroupsSortMode(uuid);
		this.setSoundsCollapsed(UiLayoutPrefs.getSoundsCollapsed(uuid));
		this.setGroupsCollapsed(UiLayoutPrefs.getGroupsCollapsed(uuid));
		this.updateGroupsSortButton();
		this.applySplitRatio();
	}

	private getContainer(soundboardUuid: string, filter: string): PlayableContainer {
		if (this.containerElement) this.containerElement.remove();

		const container = new PlayableContainer(soundboardUuid, () => this.getEmptyMessage(), false);
		container.itemPredicate = (d: IBaseData): boolean => !d.isGroup;
		container.filter = filter;
		this.containerElement = container;
		this.soundsBodyElement.append(container);

		return container;
	}

	private getEmptyMessage(): string {
		return this.containerElement?.filter ? t("sounds.searchEmpty") : t("sounds.empty");
	}

	// Groups rows

	private rebuildGroupRows(groups: IPlayableArgs[]): void {
		this.clearGroupInsertLine();
		for (const row of this.groupRows) row.remove();
		this.groupRows = [];
		for (const args of groups) this.appendGroupRow(args);
		this.updateGroupsOrder();
		this.updateGroupsEmptyMessage();
		this.applyGroupFilter();
	}

	private appendGroupRow(args: IPlayableArgs): void {
		const row = new GroupRow(args.data as IGroupData, args.isPlaying, args.isInLinkedSoundboard);
		row.onMenuRequested.addHandler(this.handleGroupMenu);
		row.onNameChanged.addHandler(this.handleGroupNameChanged);
		this.applyGroupDragFlag(row);
		this.groupRows.push(row);
		this.groupsListElement.append(row);
	}

	/** Inserts a row at the given rank of the manual group order. `initialExpanded` overrides
	 * the stored pref for just-created groups, which have no pref yet when the event arrives. */
	private insertGroupRow(args: IPlayableArgs, rank: number, initialExpanded?: boolean): void {
		const row = new GroupRow(args.data as IGroupData, args.isPlaying, args.isInLinkedSoundboard, initialExpanded);
		row.onMenuRequested.addHandler(this.handleGroupMenu);
		row.onNameChanged.addHandler(this.handleGroupNameChanged);
		this.applyGroupDragFlag(row);
		this.groupRows.splice(Math.min(rank, this.groupRows.length), 0, row);
		this.groupsListElement.append(row);
	}

	/** A renamed group takes the place of its new name. Only the display changes: the
	 * manual order (groupRows) keeps the previous sequence for the switch back to it. */
	private handleGroupNameChanged = (): void => {
		if (this.groupsSortMode === "name") this.updateGroupsOrder();
	};

	/** Orders the displayed rows: by name in "name" mode (UI only), in backend order in "manual" mode. */
	private updateGroupsOrder(): void {
		const rows = [...this.groupRows];
		if (this.groupsSortMode === "name") {
			rows.sort((a, b) => a.group.name.localeCompare(b.group.name));
		}
		// Nothing to do while the rows already are in this order. (The draft row and the
		// insert line are children of the list too, but not rows.)
		const shown = this.groupsListElement.querySelectorAll(":scope > ms-grouprow");
		if (shown.length === rows.length && rows.every((row, i) => row === shown[i])) return;
		// Moving a row takes it out of the DOM for a moment, which drops the focus of
		// whatever inside it had it: the focus is brought back once the rows are in place.
		const active = document.activeElement;
		const focused = active instanceof HTMLElement && this.groupsListElement.contains(active) ? active : null;
		// Appending moves the existing rows into the requested order.
		for (const row of rows) this.groupsListElement.append(row);
		if (focused && document.activeElement !== focused) focused.focus({ preventScroll: true });
	}

	private updateGroupsEmptyMessage(): void {
		this.groupsEmptySpan.hidden = this.groupRows.length > 0 || this.draftRow !== null;
		this.groupsEmptySpan.innerText = t("groups.empty");
	}

	private updateCounters(): void {
		const soundsCount = this.containerElement?.itemCount ?? 0;
		this.soundsTitleSpan.innerText = t("sounds.title", { count: soundsCount });
		this.groupsTitleSpan.innerText = t("groups.title", { count: this.groupRows.length });
	}

	// Search

	/** Applies the active filter to every group row: a group is shown when it is found by
	 * its own name or by anything inside it, also when its row never loaded the children.
	 * Without a filter nothing is hidden, so the names are not needed. */
	private applyGroupFilter(): void {
		for (const row of this.groupRows) {
			row.applyFilter(this.currentFilter, this.currentFilter ? this.nameIndex.descendantNames(row.group.uuid) : []);
		}
	}

	/** Applies the filter again once the pending event handlers have run: the rows rename
	 * themselves after this list (they subscribe later), and the filter reads their names. */
	private refilterGroups(): void {
		queueMicrotask((): void => this.applyGroupFilter());
	}

	/** Reads the names of the whole soundboard into the name index. A newer load (another
	 * soundboard switch) supersedes this one. */
	private loadNameIndex(): void {
		const soundboardUuid = this.currentSoundboard?.uuid;
		if (!soundboardUuid) return;
		const load = ++this.nameIndexLoad;
		void window.actions.getContainerNames(soundboardUuid).then(
			names => {
				if (load !== this.nameIndexLoad) return;
				this.nameIndex.load(soundboardUuid, names);
				this.applyGroupFilter();
			},
			() => {
				// Without the names the search falls back to what the rows loaded.
			},
		);
	}

	/** Reads the contents of a group that arrived without them (e.g. a copy): an event
	 * carries the playable, not its descendants. */
	private async resolveGroupContents(groupUuid: string): Promise<void> {
		try {
			this.nameIndex.resolve(groupUuid, await window.actions.getContainerNames(groupUuid));
		} catch {
			// The group stays findable by its own name and by what its row loaded.
		}
		this.applyGroupFilter();
	}

	// Group creation draft

	private handleGroupCreateClick(): void {
		const sb = this.currentSoundboard;
		if (!sb || sb.linkedFolder !== null) return;
		// The draft lives in the section body, so the section must be visible.
		if (this.groupsCollapsed) {
			this.setGroupsCollapsed(false);
			UiLayoutPrefs.setGroupsCollapsed(sb.uuid, false);
		}
		if (this.draftInput) {
			this.draftInput.focus();
			return;
		}
		this.openGroupDraft();
	}

	/** Shows a transient draft row at the end of the groups list. Enter or blur creates the
	 * group once (in shuffle mode), Escape discards it, and the + button creates the group
	 * and immediately opens the file picker for it. */
	private openGroupDraft(): void {
		const sbUuid = this.currentSoundboard!.uuid;
		const suggestedName = this.suggestGroupName();

		const row = document.createElement("div");
		row.classList.add("group-draft");

		const icon = document.createElement("i");
		icon.classList.add("group-draft-icon");
		icon.innerText = "layers";

		const input = document.createElement("input");
		input.type = "text";
		input.classList.add("group-draft-input");
		input.value = suggestedName;
		input.spellcheck = false;

		const addButton = document.createElement("button");
		addButton.type = "button";
		addButton.classList.add("group-draft-add");
		addButton.title = t("group.addFiles");
		addButton.setAttribute("aria-label", t("group.addFiles"));
		const addIcon = document.createElement("i");
		addIcon.innerText = "add";
		addButton.append(addIcon);

		row.append(icon, input, addButton);
		this.groupsListElement.append(row);
		this.draftRow = row;
		this.draftInput = input;
		this.updateGroupsEmptyMessage();

		let settled = false;
		const removeDraft = (): void => {
			input.removeEventListener("keydown", onKey);
			input.removeEventListener("blur", onBlur);
			row.remove();
			if (this.draftRow === row) {
				this.draftRow = null;
				this.draftInput = null;
			}
			this.updateGroupsEmptyMessage();
		};
		const settle = async (openFilePicker: boolean): Promise<void> => {
			if (settled) return;
			settled = true;
			// An empty input keeps the suggested name.
			const name = input.value.trim() || suggestedName;
			removeDraft();
			const created = await window.actions.createEmptyGroup(sbUuid, name, "shuffle");
			// The row was already expanded via the event's initialExpanded flag (the constructor
			// persists it); this write only backstops the case where the event was not handled
			// by this list (e.g. the soundboard switched during the await).
			UiLayoutPrefs.setGroupExpanded(created.uuid, true);
			if (!openFilePicker) return;
			const paths = await window.actions.browseSounds();
			if (paths.length === 0) return;
			const sounds = await window.actions.getSoundDataFromPaths(paths);
			if (sounds.length === 0) return;
			await window.actions.addSounds(sounds, created.uuid, false);
		};
		const onKey = (e: KeyboardEvent): void => {
			if (e.key === "Enter") {
				e.preventDefault();
				void settle(false);
			} else if (e.key === "Escape") {
				e.preventDefault();
				settled = true;
				removeDraft();
			}
		};
		const onBlur = (): void => { void settle(false); };
		input.addEventListener("keydown", onKey);
		input.addEventListener("blur", onBlur);
		// preventDefault keeps the input focused, so the blur does not settle the draft first.
		addButton.addEventListener("mousedown", e => {
			e.preventDefault();
			void settle(true);
		});

		input.focus();
		input.select();
	}

	/** Removes an open draft without creating anything (e.g. when the soundboard changes). */
	private removeGroupDraft(): void {
		if (!this.draftRow) return;
		this.draftRow.remove();
		this.draftRow = null;
		this.draftInput = null;
		this.updateGroupsEmptyMessage();
	}

	/** Proposes "New Group", "New Group 2", ... unique among the current groups. */
	private suggestGroupName(): string {
		const existingNames = new Set(this.groupRows.map(r => r.group.name));
		const base = t("groups.newName");
		if (!existingNames.has(base)) return base;
		let n = 2;
		while (existingNames.has(t("groups.newNameNumbered", { n }))) n++;
		return t("groups.newNameNumbered", { n });
	}

	// Group menu

	private handleGroupMenu = (e: { row: GroupRow, anchor: HTMLElement }): void => {
		this.openGroupMenu(e.row, e.anchor);
	};

	/** Opens the group popup menu next to the given button. Closes on an outside click,
	 * Escape or an item selection. */
	private openGroupMenu(row: GroupRow, anchor: HTMLElement): void {
		this.closeGroupMenu();

		const menu = document.createElement("div");
		menu.classList.add("group-context-menu");
		const group = row.group;
		const canModify = !row.isInLinkedSoundboard;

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
				this.closeGroupMenu();
				onClick();
			});
			menu.append(item);
		};

		// Built when it opens, gone when the language could change.
		addItem(t("group.menu.edit"), "edit", () => {
			const modal = new GroupModal();
			void modal.openForEdit(group.uuid);
		});
		addItem(t("group.menu.rename"), "text_format", () => row.beginRename());
		addItem(t("group.menu.addFiles"), "playlist_add", () => void this.addFilesToGroup(group.uuid), !canModify);
		addItem(t("group.menu.resetProgress"), "restart_alt",
			() => void window.actions.resetGroupProgress(group.uuid),
			group.mode !== "shuffle" && group.mode !== "sequence");
		addItem(t("group.menu.ungroup"), "ungroup", () => void this.ungroupGroup(row), !canModify);
		addItem(t("common.delete"), "delete", () => void this.deleteGroup(row), !canModify);

		document.body.append(menu);
		// Under the anchor, clamped to the viewport.
		const anchorRect = anchor.getBoundingClientRect();
		const menuRect = menu.getBoundingClientRect();
		menu.style.left = `${Math.max(8, Math.min(anchorRect.right - menuRect.width, window.innerWidth - menuRect.width - 8))}px`;
		menu.style.top = `${Math.min(anchorRect.bottom + 4, window.innerHeight - menuRect.height - 8)}px`;

		this.groupMenuElement = menu;
		window.addEventListener("mousedown", this.handleMenuOutsideMouseDown, true);
		window.addEventListener("keydown", this.handleMenuKeyDown, true);
	}

	private handleMenuOutsideMouseDown = (e: MouseEvent): void => {
		if (this.groupMenuElement && !this.groupMenuElement.contains(e.target as Node)) this.closeGroupMenu();
	};

	private handleMenuKeyDown = (e: KeyboardEvent): void => {
		if (e.key === "Escape") this.closeGroupMenu();
	};

	private closeGroupMenu(): void {
		if (!this.groupMenuElement) return;
		this.groupMenuElement.remove();
		this.groupMenuElement = null;
		window.removeEventListener("mousedown", this.handleMenuOutsideMouseDown, true);
		window.removeEventListener("keydown", this.handleMenuKeyDown, true);
	}

	private async addFilesToGroup(groupUuid: string): Promise<void> {
		const paths = await window.actions.browseSounds();
		if (paths.length === 0) return;
		const sounds = await window.actions.getSoundDataFromPaths(paths);
		if (sounds.length === 0) return;
		await window.actions.addSounds(sounds, groupUuid, false);
	}

	/** Deletes the group, asking for confirmation when it still contains entries.
	 * The audio files on disk are never removed. */
	private async deleteGroup(row: GroupRow): Promise<void> {
		if (!await confirmGroupDeletion(row.group)) return;
		fireCommand(window.actions.deletePlayable(row.group.uuid));
	}

	/** Ungroups the group after confirming with the user. */
	private async ungroupGroup(row: GroupRow): Promise<void> {
		if (!await confirmGroupUngroup(row.group)) return;
		fireCommand(window.actions.ungroupGroup(row.group.uuid));
	}

	// Handlers

	private handlePlayablesAdded = (e: PlayablesAddedArgs): void => {
		// Tracked for every parent, not only for the root: what a group contains decides
		// whether the search finds it.
		for (const groupUuid of this.nameIndex.add(e.parentUuid, e.playables.map(p => p.playable), e.index)) {
			void this.resolveGroupContents(groupUuid);
		}
		this.refilterGroups();
		if (!this.currentSoundboard || e.parentUuid !== this.currentSoundboard.uuid) return;
		const isInLinkedSoundboard = this.currentSoundboard.linkedFolder !== null;
		let index = e.index;
		let groupsAdded = false;
		for (const added of e.playables) {
			if (added.playable.isGroup) {
				// The rank among the displayed groups is the number of groups preceding
				// the backend insertion index; without an index the group is appended.
				const rank = index !== undefined && this.containerElement
					? this.containerElement.countGroupsBefore(index)
					: this.groupRows.length;
				this.insertGroupRow({
					data: added.playable,
					isPlaying: added.isPlaying,
					isInLinkedSoundboard,
				}, rank, e.initialExpanded);
				groupsAdded = true;
			}
			if (index !== undefined) index += 1;
		}
		if (groupsAdded) {
			this.updateGroupsOrder();
			this.updateGroupsEmptyMessage();
		}
		this.updateCountersAfterEvent();
	};

	private handlePlayableChanged = (playable: IBaseData): void => {
		// A renamed group, or anything renamed inside one, changes what the search finds.
		this.nameIndex.rename(playable.uuid, playable.name);
		this.refilterGroups();
	};

	private handlePlayableRemoved = (playable: IBaseData): void => {
		this.nameIndex.remove(playable.uuid);
		this.refilterGroups();
		const index = this.groupRows.findIndex(row => row.group.uuid === playable.uuid);
		if (index >= 0) {
			this.groupRows[index]!.remove();
			this.groupRows.splice(index, 1);
			this.updateGroupsEmptyMessage();
			this.updateGroupsOrder();
		}
		this.updateCountersAfterEvent();
	};

	private handleContainerSorted = (e: ContainerSortedArgs): void => {
		this.nameIndex.sort(e.containerUuid, e.itemsUuids);
		if (!this.currentSoundboard || e.containerUuid !== this.currentSoundboard.uuid) return;
		// Keep the manual order in sync with the backend; the name order is unaffected.
		this.groupRows.sort((a, b) => e.itemsUuids.indexOf(a.group.uuid) - e.itemsUuids.indexOf(b.group.uuid));
		this.updateGroupsOrder();
	};

	/** The sounds container handles the same events after this list (it subscribes later),
	 * so the sounds counter is read in a microtask when its state is up to date. */
	private updateCountersAfterEvent(): void {
		queueMicrotask((): void => this.updateCounters());
	}
}
