/**
 * The window: what it shows when it starts, and what its commands do.
 *
 * A window is created anew every time it leaves the tray, so it owns no state of its own.
 * `start()` runs once the transport is bound (`main.ts`): it hydrates everything from the
 * snapshot of the backend (`getInitialContent`) and from the dictionary of
 * `getLocalization`, and from then on the window only follows the events.
 */

import {
	Dropdown,
	FileDropArea,
	GroupDragGhost,
	KeyRecorder,
	MessageHost,
	PlayableItem,
	PlayableList,
	SearchBox,
	SettingsForm,
	Slider,
	SoundboardList,
	Toggler,
	Tooltip,
} from "./elements";
import { ConfirmModal, MessageModal, MSModal, NewsModal } from "./modals";
import showSourceCleanupFailures from "./modals/sourceCleanupNotice";
import { presentCommandError } from "../ipc/commandError";
import * as MessageQueue from "./messageQueue";
import MSR from "./msr";
import { playUiSound } from "./uiSounds";
import Actions from "./util/actions";
import { fireCommand } from "./util/fireCommand";
import { loadDeviceDropdowns, selectDevices } from "./util/devices";
import UiLayoutPrefs from "./util/uiLayoutPrefs";
import Utils, { keyCap } from "./util/utils";
import type { DragEventArgs } from "./draggableManager";
import {
	applyStaticTranslations,
	bindLanguage,
	bundledLanguages,
	getLocale,
	hydrateLocalization,
	isLocalizationSnapshot,
	t,
	tDom,
	type LanguageInfo,
	type Locale,
} from "../i18n";
import { describeCommandError } from "../ipc/commandError";
import type { UpdaterState } from "../shared/interfaces";
import type { AudioDeviceInfo, ISettingsData, ISoundboardData } from "../shared/models/dataInterfaces";
import Message from "../shared/models/message";
import { actionState } from "../shared/quickActions";
import type { Transport } from "../transport";

//#region Elements

let messageHost!: MessageHost;

//#region Left
let msbutton!: HTMLButtonElement;
let soundboardList!: SoundboardList;
let updateButton!: HTMLElement;
let addSoundboardButton!: HTMLElement;
let addSoundboardDropArea!: FileDropArea;
//#endregion

//#region Right
let panelRight!: HTMLDivElement;
let searchBox!: SearchBox;
let playableList!: PlayableList;
let openFolderButton!: HTMLElement;

//#region Action Panel
let deviceSettings!: HTMLDivElement;
let quickSettings!: HTMLDivElement;
let deviceSettingsButton!: HTMLElement;
let quickSettingsButton!: HTMLElement;
let stopAllButton!: HTMLElement;

//#region Devices
let mainDeviceDropdown!: Dropdown;
let secondaryDeviceDropdown!: Dropdown;
let mainDeviceVolumeSlider!: Slider;
let secondaryDeviceVolumeSlider!: Slider;
//#endregion

//#region QuickSettings
let enableKeybindsToggler!: Toggler;
let overlapSoundsToggler!: Toggler;
let loopSoundsToggler!: Toggler;
//#endregion

//#region Settings
let settingsForm!: SettingsForm;
//#endregion

//#endregion

//#endregion

//#region State

/** The application the window talks to: asked for a dictionary again when the language changes. */
let application!: Transport;
/** The settings as they were saved last: what the settings form starts from. */
let latestSettings!: ISettingsData;
/** The output devices the backend listed last. */
let latestDevices: readonly AudioDeviceInfo[] = [];
/** The languages the backend can offer: the ones its dictionary came with, the built-in
 * ones until it answered. */
let languages: readonly LanguageInfo[] = bundledLanguages;
/** Whether the folder of a linked soundboard can be shown (`updatePlayableListButtons`). */
let canOpenFolder = true;

//#endregion

export async function start(transport: Transport): Promise<void> {
	application = transport;
	// The folder of a linked soundboard is shown by navigating to it, which only a page of a
	// browser is allowed to: inside Tauri the command stays out of sight until the backend
	// opens the folder itself.
	canOpenFolder = !transport.isNative;

	getElementReferences();
	addElementListeners();
	initSidebarResizer();
	initVolumeSliders();

	MessageQueue.setHost(messageHost);

	// The current soundboard may change while the window loads (a hotkey, the tray): the list
	// of sounds follows it by its own handler. What was last heard is kept, to know at the end
	// whether the items of the snapshot still belong to the soundboard shown.
	let liveCurrentBoard = null as ISoundboardData | null;
	const trackCurrentSoundboard = (sb: ISoundboardData): void => {
		liveCurrentBoard = sb;
		updatePlayableListButtons(sb.linkedFolder !== null);
	};
	window.events.currentSoundboardChanged.addHandler(trackCurrentSoundboard);

	const content = await transport.getInitialContent();
	latestSettings = content.settings;
	latestDevices = content.audioDevices;
	await hydrateLocalization(() => readLocalization(transport), { fallbackLocale: content.settings.locale });
	// A window that starts in English, the language of the bundled catalogs, is not told that
	// anything changed: the markup is translated once here, all the same.
	applyStaticTranslations();
	document.documentElement.lang = getLocale();
	void initLogoTooltip();

	// The copies that go on playing from before this window existed, for the seekbar.
	MSR.instance.playback.restore(content.playingInstances);

	loadDevicesPanel(content.audioDevices, content.settings);
	loadQuickSettings(content.settings);

	window.events.keybindsStateChanged.addHandler(state => {
		void playUiSound(state ? "on" : "off");
		enableKeybindsToggler.isOn = state;
	});
	window.events.overlapSoundsStateChanged.addHandler(state => overlapSoundsToggler.isOn = state);
	window.events.loopSoundsChanged.addHandler(state => loopSoundsToggler.isOn = state);
	window.events.soundsAddFailed.addHandler(showSoundsAddFailed);
	window.events.settingsChanged.addHandler(handleSettingsChanged);
	window.events.windowFocusChanged.addHandler(focused => document.body.classList.toggle("focused", focused));

	MSR.instance.draggableManager.onDragUpdate.addHandler(handleDragMove);
	MSR.instance.draggableManager.onDragEnd.addHandler(handleDragEnd);

	if (content.shouldShowChangelog) {
		const modal = await NewsModal.load();
		void modal.open();
		window.actions.flagChangelogViewed();
	}

	// The soundboard of the snapshot, which its items belong to: the one it says is current, else
	// the one the settings select.
	const snapshotBoard: ISoundboardData | undefined = (content.currentSoundboardUuid
		? content.soundboards.find(sb => sb.uuid === content.currentSoundboardUuid)
		: undefined)
		?? content.soundboards[content.settings.selectedSoundboard]
		?? content.soundboards[0];
	const snapshotCurrent: ISoundboardData | null = snapshotBoard ?? null;

	const initialSelected = liveCurrentBoard ?? snapshotCurrent;
	for (const sb of content.soundboards) soundboardList.addSoundboard(sb, sb.uuid === initialSelected?.uuid);

	// Changed while the window loaded: the items of the snapshot are of another soundboard, so
	// the ones of the soundboard shown are asked for, and never mixed with them.
	if (liveCurrentBoard) {
		const target = liveCurrentBoard;
		const generation = playableList.beginSelection(target.uuid);
		try {
			const items = await window.actions.getContainerItems(target.uuid);
			if (playableList.isCurrentSelection(generation, target.uuid)) {
				playableList.loadItems(items, target);
				updatePlayableListButtons(target.linkedFolder !== null);
			}
		} catch {
			// A stale or cancelled load for a switched/removed soundboard must not disturb the UI.
		}
	} else if (snapshotCurrent) {
		playableList.loadItems(content.initialPlayables, snapshotCurrent);
		updatePlayableListButtons(snapshotCurrent.linkedFolder !== null);
	}

	if (content.unfinishedImports?.length) {
		void recoverUnfinishedImports(content.unfinishedImports);
	}
}

/** Offers the user to resume or cancel unfinished imports detected in the journal at startup,
 * reusing the original `operationId` and parameters on resume. */
async function recoverUnfinishedImports(imports: readonly import("../shared/models/dataInterfaces").IUnfinishedImport[]): Promise<void> {
	for (const op of imports) {
		const names = op.playables.map(p => p.name || p.path).join(", ");
		const resume = await new ConfirmModal(
			t("errors.sounds.addFailed"),
			`${names} (${op.operationId})`,
			t("common.add"),
			false,
		).ask();
		try {
			if (resume) {
				const result = await window.actions.addSounds(
					op.playables,
					op.destinationId,
					op.moveFile,
					op.startIndex ?? undefined,
					op.operationId,
				);
				if (result.status === "saved" && result.cleanupFailures?.length) {
					showSourceCleanupFailures(result.cleanupFailures);
				} else if (result.status === "saveFailed") {
					void new MessageModal(t("errors.library.saveFailed"), result.error, true).open();
				}
			} else {
				await window.actions.cancelUnfinishedImport(op.operationId);
			}
		} catch (error) {
			void new MessageModal(
				t("errors.sounds.addFailed"),
				presentCommandError(error, t("errors.sounds.addFailed")),
				true,
			).open();
		}
	}
}

/** Asks for the dictionary, and keeps the languages it comes with. */
async function readLocalization(transport: Transport): Promise<unknown> {
	const snapshot = await transport.getLocalization();
	if (isLocalizationSnapshot(snapshot)) languages = snapshot.languages;
	return snapshot;
}

async function initLogoTooltip(): Promise<void> {
	const version = await window.actions.getVersion();
	const tooltip = new Tooltip();
	tooltip.side = "right";
	// The name of the application is not translated.
	bindLanguage(() => {
		tooltip.tooltipText = t("app.version", { version });
		msbutton.setAttribute("aria-label", tooltip.tooltipText);
	});
	tooltip.attach(msbutton);
}

function initVolumeSliders(): void {
	for (const slider of [mainDeviceVolumeSlider, secondaryDeviceVolumeSlider]) {
		slider.max = 1;
		slider.step = 0.01;
		slider.labelTextGenerator = Utils.volumeLabelGenerator;
	}
}

function updatePlayableListButtons(isLinked: boolean): void {
	openFolderButton.style.display = isLinked && canOpenFolder ? "" : "none";
}

function loadDevicesPanel(devices: readonly AudioDeviceInfo[], settings: ISettingsData): void {
	loadDeviceDropdowns(mainDeviceDropdown, secondaryDeviceDropdown, devices);
	selectDevices(mainDeviceDropdown, secondaryDeviceDropdown, settings);
	setVolumes(settings);
}

function setVolumes(settings: ISettingsData): void {
	mainDeviceVolumeSlider.value = settings.mainDeviceVolume;
	secondaryDeviceVolumeSlider.value = settings.secondaryDeviceVolume;
}

function loadQuickSettings(settings: ISettingsData): void {
	enableKeybindsToggler.isOn = actionState(settings, "toggleKeybinds");
	overlapSoundsToggler.isOn = actionState(settings, "toggleSoundOverlap");
	loopSoundsToggler.isOn = actionState(settings, "toggleSoundLooping");
}

function getElementReferences(): void {
	messageHost = document.getElementById("message-host") as MessageHost;

	msbutton = document.getElementById("logo") as HTMLButtonElement;
	soundboardList = document.getElementById("soundboardlist") as unknown as SoundboardList;
	updateButton = document.getElementById("update-button") as HTMLElement;
	addSoundboardButton = document.getElementById("button-addSoundboard") as HTMLElement;
	addSoundboardDropArea = document.getElementById("droparea-addSoundboard") as unknown as FileDropArea;

	panelRight = document.getElementById("panel-right") as HTMLDivElement;
	searchBox = document.getElementById("searchbox") as unknown as SearchBox;
	playableList = document.getElementById("soundlist") as unknown as PlayableList;
	openFolderButton = document.getElementById("open-folder-button") as HTMLElement;

	deviceSettings = document.getElementById("devicesettings") as HTMLDivElement;
	quickSettings = document.getElementById("quicksettings") as HTMLDivElement;
	deviceSettingsButton = document.getElementById("btndevicesettings") as HTMLElement;
	quickSettingsButton = document.getElementById("btnquicksettings") as HTMLElement;
	stopAllButton = document.getElementById("button-stopAll") as HTMLElement;

	mainDeviceDropdown = deviceSettings.querySelector("#dropdown-mainDevice") as unknown as Dropdown;
	secondaryDeviceDropdown = deviceSettings.querySelector("#dropdown-secondaryDevice") as unknown as Dropdown;
	mainDeviceVolumeSlider = deviceSettings.querySelector("#slider-mainDeviceVolume") as unknown as Slider;
	secondaryDeviceVolumeSlider = deviceSettings.querySelector("#slider-secondaryDeviceVolume") as unknown as Slider;

	enableKeybindsToggler = quickSettings.querySelector("#toggler-enableKeybinds") as unknown as Toggler;
	overlapSoundsToggler = quickSettings.querySelector("#toggler-overlapSounds") as unknown as Toggler;
	loopSoundsToggler = quickSettings.querySelector("#toggler-loopSounds") as unknown as Toggler;

	settingsForm = document.getElementById("settings") as unknown as SettingsForm;
}

function addElementListeners(): void {
	// This prevents scrolling with the middle mouse button.
	// It is necessary to allow clicking on playables with the middle mouse button.
	document.addEventListener("mousedown", e => {
		if (e.button === 1) e.preventDefault();
	});

	window.addEventListener("click", closeActionPanelContainers);
	window.addEventListener("contextmenu", closeActionPanelContainers);

	window.addEventListener("keyup", (ev) => {
		if (KeyRecorder.hasActiveRecorder) return;
		if (ev.ctrlKey && (ev.key == "+" || ev.key == "=")) window.actions.zoomIncrement(0.1);
		else if (ev.ctrlKey && ev.key == "-") window.actions.zoomIncrement(-0.1);
		else if (ev.ctrlKey && ev.key == "0") window.actions.zoomReset();
	});

	msbutton.addEventListener("click", () => {
		void new MSModal().open();
	});

	addSoundboardButton.addEventListener("click", () => {
		void Actions.addSoundboard();
	});

	addSoundboardButton.addEventListener("mouseenter", () => {
		const d = MSR.instance.draggableManager.currentGhost;
		if (d instanceof PlayableItem) {
			d.canAddToNewLocation = true;
		}
	});

	addSoundboardButton.addEventListener("mouseleave", () => {
		const d = MSR.instance.draggableManager.currentGhost;
		if (d instanceof PlayableItem) {
			d.canAddToNewLocation = false;
		}
	});

	addSoundboardDropArea.onEnter.addHandler(() => addSoundboardButton.classList.add("hover"));
	addSoundboardDropArea.onLeave.addHandler(() => addSoundboardButton.classList.remove("hover"));

	addSoundboardDropArea.onDrop.addHandler(async e => {
		addSoundboardButton.classList.remove("hover");
		const paths = await Utils.getValidSoundPaths(e);
		if (paths) {
			const sbId = await Actions.addSounds(paths, null);
			if (sbId) window.actions.setCurrentSoundboard(sbId);
		}
	});

	updateButton.addEventListener("click", () => {
		window.actions.installUpdate();
	});

	openFolderButton.addEventListener("click", async () => {
		if (!canOpenFolder) return;
		const currentSoundboard = await window.actions.getCurrentSoundboard();
		// The page goes to the folder, which the browser lists on its own.
		if (currentSoundboard?.linkedFolder) window.location.href = currentSoundboard.linkedFolder;
	});

	searchBox.onInput.addHandler(v => {
		playableList.filter(v);
	});

	searchBox.onButtonClick.addHandler(() => {
		playableList.filter("");
	});

	// The search box builds its field in code: its texts are messages all the same.
	const searchInput = searchBox.querySelector<HTMLInputElement>("#soundlist-searchbox");
	const searchButton = searchBox.querySelector("#soundlist-searchbox-button");
	bindLanguage(() => {
		if (searchInput) searchInput.placeholder = t("search.placeholder");
		searchButton?.setAttribute("aria-label", t("search.toggle"));
	});

	playableList.onItemDragStart.addHandler(async () => {
		const settings = await window.actions.getSettings();
		if (settings.showSoundDragTutorial) {
			showPlayableDragTutorial();
			window.actions.saveSettings({ showSoundDragTutorial: false });
		}
	});

	//#region Action Panel

	stopAllButton.addEventListener("click", () => {
		window.actions.stopAll();
	});

	deviceSettingsButton.addEventListener("click", () => {
		deviceSettings.classList.toggle("closed");
	});

	quickSettingsButton.addEventListener("click", () => {
		quickSettings.classList.toggle("closed");
	});

	overlapSoundsToggler.onToggle.addHandler(() => {
		void window.actions.executeQuickAction("toggleSoundOverlap");
	});

	mainDeviceVolumeSlider.onValueChange.addHandler(s => {
		window.actions.setMainDevice(undefined, s.value);
	});

	mainDeviceVolumeSlider.onInput.addHandler(s => {
		// Heard right away; saved once the slider is let go.
		window.actions.setDeviceVolumeLive("main", s.value);
	});

	secondaryDeviceVolumeSlider.onValueChange.addHandler(s => {
		window.actions.setSecondaryDevice(undefined, s.value);
	});

	secondaryDeviceVolumeSlider.onInput.addHandler(s => {
		window.actions.setDeviceVolumeLive("secondary", s.value);
	});

	mainDeviceDropdown.onSelectedItem.addHandler(item => {
		if (typeof item?.value === "string") window.actions.setMainDevice(item.value);
	});

	secondaryDeviceDropdown.onSelectedItem.addHandler(item => {
		if (typeof item?.value === "string") window.actions.setSecondaryDevice(item.value);
	});

	enableKeybindsToggler.onToggle.addHandler(() => {
		void window.actions.executeQuickAction("toggleKeybinds");
	});

	loopSoundsToggler.onToggle.addHandler(() => {
		void window.actions.executeQuickAction("toggleSoundLooping");
	});

	//#endregion

	//#region Settings

	const openSettingsButton = document.getElementById("button-openSettings");
	openSettingsButton?.addEventListener("click", () => { void openSettings(); });
	const quitAppButton = document.getElementById("button-quitApp");
	quitAppButton?.addEventListener("click", () => { window.actions.quitApp(); });
	bindLanguage(() => {
		if (openSettingsButton) openSettingsButton.title = t("settings.open");
		if (quitAppButton) quitAppButton.title = t("app.quit");
	});
	settingsForm.onClosed.addHandler(() => panelRight.classList.remove("settings-open"));

	//#endregion
}

function closeActionPanelContainers(e: MouseEvent): void {
	if (!e.composedPath().includes(deviceSettings) &&
		!e.composedPath().includes(deviceSettingsButton) &&
		!deviceSettings.classList.contains("closed")
	) {
		deviceSettings.classList.add("closed");
	}

	if (!e.composedPath().includes(quickSettings) &&
		!e.composedPath().includes(quickSettingsButton) &&
		!quickSettings.classList.contains("closed")
	) {
		quickSettings.classList.add("closed");
	}
}

function closeActionPanels(): void {
	deviceSettings.classList.add("closed");
	quickSettings.classList.add("closed");
}

function showPlayableDragTutorial(): void {
	// Built as nodes: the message carries key caps, which a translation places and never holds.
	const message = document.createElement("div");
	for (const key of ["tutorial.dragCopy", "tutorial.dragGroup"] as const) {
		const paragraph = document.createElement("p");
		paragraph.append(tDom(key, { key: keyCap(key === "tutorial.dragCopy" ? "Ctrl" : "Shift") }));
		message.append(paragraph);
	}
	MessageQueue.pushMessage(new Message(message));

	const tt = new Tooltip();
	tt.side = "left";
	tt.isAutomatic = false;
	bindLanguage(() => { tt.tooltipText = t("tutorial.dragHere"); });
	tt.attach(addSoundboardButton);
	tt.show();

	addSoundboardButton.classList.add("shiny");
	addSoundboardButton.addEventListener("mouseover", () => {
		addSoundboardButton.classList.remove("shiny");
		tt.hide();
	});
}

function showSoundsAddFailed(failures: string[]): void {
	// A list built as nodes: a reason is the system's own text, shown as it is.
	const content = document.createElement("div");
	content.append(tDom("sounds.addFailed.text", {}));
	const list = document.createElement("ul");
	for (const reason of failures) {
		const item = document.createElement("li");
		item.textContent = reason;
		list.append(item);
	}
	content.append(list);
	void new MessageModal(t("sounds.addFailed.title"), content, true).open();
}


//#region Settings

/** Shows the settings in place of the soundboard. The form is filled with what is saved,
 * and with the devices as they are now. */
async function openSettings(): Promise<void> {
	closeActionPanels();
	panelRight.classList.add("settings-open");
	// The form is shown at once, with the devices listed when the window loaded: a hotkey can be
	// recorded before the devices answer.
	settingsForm.open(latestSettings, latestDevices, languages);
	const gen = settingsForm.generation;
	try {
		latestDevices = await window.actions.getAudioDevices();
		// Only for the opening that asked: closed and opened again meanwhile, it is not this one.
		settingsForm.updateDevices(latestDevices, gen);
	} catch (error) {
		// The devices listed when the window loaded will do.
		console.warn(describeCommandError(error));
	}
}

function handleSettingsChanged(settings: ISettingsData): void {
	latestSettings = settings;
	// The language follows what was saved, wherever it was saved (the settings form, the tray).
	if (settings.locale !== getLocale()) void switchLanguage(settings.locale);
	// The rest is what the window shows already, unless it changed from elsewhere.
	loadQuickSettings(settings);
	selectDevices(mainDeviceDropdown, secondaryDeviceDropdown, settings);
	setVolumes(settings);
}

/** Changes the language of the whole interface, without reloading anything: everything shown
 * translates itself again (`bindLanguage`), and what plays goes on playing. */
async function switchLanguage(locale: Locale): Promise<void> {
	// The dictionary of the backend knows the language packs found next to the executable;
	// the built-in catalogs are what the window falls back on when it does not answer.
	await hydrateLocalization(() => readLocalization(application), { fallbackLocale: locale, attempts: 3 });
}

//#endregion

//#region Sidebar resizing

const sidebarMinWidth = 180;
const sidebarMaxWidth = 500;
const rightPanelMinWidth = 280;
const sidebarResizerWidth = 6;

let sidebarResizer!: HTMLDivElement;
let panelLeft!: HTMLDivElement;

function initSidebarResizer(): void {
	sidebarResizer = document.getElementById("sidebar-resizer") as HTMLDivElement;
	panelLeft = document.getElementById("panel-left") as HTMLDivElement;

	// Restore the saved width, clamped against the current window size.
	const savedWidth = UiLayoutPrefs.getSidebarWidth();
	if (savedWidth !== null) applySidebarWidth(savedWidth);

	sidebarResizer.addEventListener("mousedown", e => {
		if (e.button !== 0) return;
		e.preventDefault();

		const startX = e.clientX;
		const startWidth = panelLeft.offsetWidth;
		sidebarResizer.classList.add("dragging");
		document.body.classList.add("sidebar-resizing");

		const onMouseMove = (ev: MouseEvent): void => applySidebarWidth(startWidth + ev.clientX - startX);
		const onMouseUp = (): void => {
			window.removeEventListener("mousemove", onMouseMove);
			window.removeEventListener("mouseup", onMouseUp);
			sidebarResizer.classList.remove("dragging");
			document.body.classList.remove("sidebar-resizing");
			UiLayoutPrefs.setSidebarWidth(panelLeft.offsetWidth);
		};

		window.addEventListener("mousemove", onMouseMove);
		window.addEventListener("mouseup", onMouseUp);
	});

	// Keep the right panel usable when the window gets narrower.
	window.addEventListener("resize", () => applySidebarWidth(panelLeft.offsetWidth));
}

/** Applies the sidebar width, clamped to its bounds and the available window width. */
function applySidebarWidth(width: number): void {
	const maxAvailable = window.innerWidth - rightPanelMinWidth - sidebarResizerWidth;
	const clamped = Math.min(sidebarMaxWidth, Math.max(sidebarMinWidth, Math.min(width, maxAvailable)));
	panelLeft.style.width = `${clamped}px`;
}

//#endregion

//#region Handlers

const handleDragMove = (e: DragEventArgs): void => {
	const g = e.ghost;
	if (g instanceof GroupDragGhost) {
		const overAddSoundboard = document.elementsFromPoint(e.pos.x, e.pos.y).includes(addSoundboardButton);
		if (overAddSoundboard && !g.payload.isGroupDrag) {
			// A child sound dropped here moves to a new soundboard (handled on drag end).
			playableList.dragItemOutside();
		} else {
			playableList.dragItem(e.pos, g);
		}
		return;
	}
	if (!(g instanceof PlayableItem)) return;

	const pointElements = document.elementsFromPoint(e.pos.x, e.pos.y);
	if (pointElements.includes(addSoundboardButton)) {
		g.canAddToNewLocation = true;
		g.isMovingToNewLocation = true;
		g.newLocationName = t("soundboard.new");
		playableList.dragItemOutside();
	} else {
		playableList.dragItem(e.pos, g);
	}
};

const handleDragEnd = (e: DragEventArgs): void => {
	const g = e.ghost;
	if (g instanceof GroupDragGhost) {
		const overAddSoundboard = document.elementsFromPoint(e.pos.x, e.pos.y).includes(addSoundboardButton);
		if (overAddSoundboard && !g.payload.isGroupDrag) {
			fireCommand(window.actions.copyOrMovePlayable(g.payload.playable.uuid, null, !g.payload.inCopyMode, 0));
		} else {
			playableList.dropItem(e.pos, g);
		}
		return;
	}
	if (!(g instanceof PlayableItem)) return;

	const pointElements = document.elementsFromPoint(e.pos.x, e.pos.y);
	if (pointElements.includes(addSoundboardButton)) {
		fireCommand(window.actions.copyOrMovePlayable(g.playable.uuid, null, !g.inCopyMode, 0));
	} else {
		playableList.dropItem(e.pos, g);
	}
};

//#endregion
