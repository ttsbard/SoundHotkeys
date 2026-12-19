/**
 * The settings, on a tab of their own (`ms-settings`).
 *
 * The command under the list of groups opens the form in place of the soundboard
 * (`renderer/index.ts`), and "Back" returns to it. Every change is saved as it is made, field
 * by field (`util/settingsQueue.ts`): nothing waits for the form to be left, and leaving it
 * undoes nothing. A save the backend refuses is said, and the field goes back to what is saved
 * unless it changed again meanwhile.
 *
 * The language follows once the backend confirmed the save, without the window being reloaded
 * (`docs/roadmaps/004-localization.md` of the fork); the theme is shown from the pick on, and
 * from then on it is the form that colors the window, with the theme its list shows.
 *
 * The zoom is the webview's own scale, applied as the slider moves, and saved like any other
 * setting: the window is made again with it.
 *
 * The output devices are saved by their id, as any field is. The lists select what the profile
 * names without writing: a device that is unplugged has the system default, or none, stand in
 * for it on the list alone, and is selected again by a listing that has it — only a pick of the
 * user replaces it.
 *
 * The starting and the behavior of the window is one block
 * (`docs/roadmaps/07-startup-and-window.md`): two flags of starting with Windows — the second
 * only while the first is on — and two lists of their own, of what the `−` and the × of the
 * title bar do. Under the list of the × is what hiding in the tray means: the application goes
 * on in the background, and the way out is the menu of the tray, `Alt+F4` or the close of the
 * system.
 *
 * The folders are said in one section (`docs/roadmaps/10-folders.md`): where the profile is,
 * and where the sounds are, each with the way to open it in the file manager. The sounds are
 * moved to another folder — or back to the standard one — only through the dialog of the
 * transfer that opens from «Change…» and «Reset»: the move is confirmed, said while it goes
 * on, and the paths of the cards follow the files.
 */

import { bindLanguage, getLocale, plural, t, tDom, type LanguageInfo, type Locale, type MessageKey } from "../i18n";
import { Event, ExposedEvent } from "../shared/events";
import { KeysRecordedArgs } from "../shared/interfaces";
import type { AudioDeviceInfo, CloseAction, ISettingsData, StorageInfo, Theme } from "../shared/models/dataInterfaces";
import { themes } from "../shared/models/dataInterfaces";
import { actionHotkeyMessageKeys, actionKeys, actionNames, type ActionName } from "../shared/quickActions";
import { UPDATES_MAX_INTERVAL_DAYS, UPDATES_MIN_INTERVAL_DAYS, type UpdateSettings } from "../shared/updates";
import { Dropdown, KeyRecorder, Slider, Toggler } from "./elements";
import { DropDownItem as DropdownItem } from "./elements/dropdown";
import { HotkeyConflictModal, MessageModal, Modal, SoundsTransferModal } from "./modals";
import { presentCommandError, describeCommandError } from "../ipc/commandError";
import { DEFAULT_DEVICE_ID, NO_DEVICE_ID, loadDeviceDropdowns, selectDevice, selectDevices } from "./util/devices";
import { applyReassignments, findHotkeyConflicts, HotkeyOwner } from "./util/hotkeyConflicts";
import { sameKeys, SettingsField, SettingsChange, SettingsQueue, SettingsRefusal } from "./util/settingsQueue";
import Utils, { keyCap } from "./util/utils";
import { applyTheme } from "./util/theme";

/** What the user answers the dialog about a taken combination. */
type ConflictChoice = Awaited<ReturnType<HotkeyConflictModal["ask"]>>;

/** The zoom a profile without one is at. */
const defaultZoom = 1;

/** Whether two values of one field differ: lists of keys by what they hold, the schedule of
 * the update checks by its fields, the rest by value. */
function differs(was: unknown, now: unknown): boolean {
	if (Array.isArray(was) || Array.isArray(now)) {
		return !sameKeys(was as number[] | undefined, now as number[] | undefined);
	}
	if (isUpdateSettings(was) && isUpdateSettings(now)) {
		return was.startupCheckEnabled !== now.startupCheckEnabled
			|| was.periodicCheckEnabled !== now.periodicCheckEnabled
			|| was.checkIntervalDays !== now.checkIntervalDays;
	}
	return was !== now;
}

function isUpdateSettings(value: unknown): value is UpdateSettings {
	if (typeof value !== "object" || value === null) return false;
	const schedule = value as Partial<UpdateSettings>;
	return typeof schedule.startupCheckEnabled === "boolean"
		&& typeof schedule.periodicCheckEnabled === "boolean"
		&& typeof schedule.checkIntervalDays === "number";
}

export default class SettingsForm extends HTMLElement {
	private languageElement!: Dropdown;
	private themeElement!: Dropdown;
	private mainDeviceElement!: Dropdown;
	private secondaryDeviceElement!: Dropdown;
	private mainVolumeElement!: Slider;
	private secondaryVolumeElement!: Slider;
	private readonly quickActionRecorders = new Map<ActionName, KeyRecorder>();
	private pttRecorder!: KeyRecorder;
	private startLoginToggler!: Toggler;
	private startMinimizedToggler!: Toggler;
	private minimizeDropdown!: Dropdown;
	private closeDropdown!: Dropdown;
	private processKeysOnReleaseToggler!: Toggler;
	/** The paths of the folders, and the reset that is only on while the sounds are somewhere
	 * but the standard folder (`docs/roadmaps/10-folders.md`). */
	private configDirElement!: HTMLSpanElement;
	private soundsDirElement!: HTMLSpanElement;
	private resetSoundsButton!: HTMLButtonElement;
	private storageInfo: StorageInfo | null = null;
	private zoomElement!: Slider;
	private zoomHintElement!: HTMLParagraphElement;
	/** The switches and the interval of the update checks (`docs/roadmaps/09-updates.md`). */
	private updatesStartupToggler!: Toggler;
	private updatesPeriodicToggler!: Toggler;
	private updatesIntervalElement!: Dropdown;
	private updatesIntervalHintElement!: HTMLParagraphElement;
	/** What hiding in the tray means, said under the list of the ×. */
	private closeHintElement!: HTMLParagraphElement;
	/** Says at the head of the section of the devices that they could not be listed. */
	private devicesNotice!: HTMLDivElement;
	private devicesNoticeText!: HTMLSpanElement;
	private devicesRetryButton!: HTMLButtonElement;
	/** The devices as they were listed last: what the lists are filled with again when the
	 * language changes. */
	private listedDevices: readonly AudioDeviceInfo[] = [];

	private titleElement!: HTMLHeadingElement;
	private backButton!: HTMLButtonElement;
	/** The labels above the controls, translated again when the language changes. */
	private readonly labels: Array<{ element: HTMLElement, key: MessageKey }> = [];
	private detachLanguage: (() => void) | null = null;

	/** Every change goes through here: one write at a time, the rest waiting by field. */
	private readonly writer = new SettingsQueue();
	private isOpen = false;
	// Incremented when the form opens or closes: a delayed listing of the devices is from
	// the opening that asked for it, and is dropped when it belongs to one that ended.
	private openGeneration = 0;
	/** The settings as the backend last told them (`confirm`): what a refused write puts a
	 * field back to, and what the devices fall back on when one is gone. */
	private loadedSettings!: ISettingsData;
	/** The languages the backend offers, as the form was opened with them. */
	private languages: readonly LanguageInfo[] = [];
	/** True while a dialog of the form's own is open: the form must not react to Escape, so
	 * the first one answers the dialog alone. */
	private saying = false;
	/** True while the conflict dialog is open on top: the form must not react to Escape, so
	 * the first one answers the dialog alone. */
	private resolvingConflict = false;

	private readonly _closed = new Event<void>();
	/** Raised when the form goes away. */
	public get onClosed(): ExposedEvent<void> { return this._closed.expose(); }

	private readonly _retryDevices = new Event<void>();
	/** Raised when the user asks for the devices again, their listing having failed. */
	public get onRetryDevices(): ExposedEvent<void> { return this._retryDevices.expose(); }

	protected connectedCallback(): void {
		this.build();
		// Binds the texts, and translates them once right away.
		this.detachLanguage = bindLanguage(() => this.updateTexts());
		window.events.zoomFactorChanged.addHandler(this.handleZoomFactorChanged);
		window.events.settingsChanged.addHandler(this.handleSettingsChanged);
		window.events.flushRequested.addHandler(this.handleFlushRequested);
		this.writer.onRefused.addHandler(this.handleRefused);
	}

	protected disconnectedCallback(): void {
		window.events.zoomFactorChanged.removeHandler(this.handleZoomFactorChanged);
		window.events.settingsChanged.removeHandler(this.handleSettingsChanged);
		window.events.flushRequested.removeHandler(this.handleFlushRequested);
		this.writer.onRefused.removeHandler(this.handleRefused);
		document.removeEventListener("keyup", this.handleKeyUp);
		this.detachLanguage?.();
		this.detachLanguage = null;
	}

	/** The opening the form is on: how many times it was opened or closed so far. */
	public get generation(): number { return this.openGeneration; }

	/** Tells the settings as the backend has them when the window loads, before it tells of
	 * them itself: what every change starts from. */
	public note(settings: ISettingsData): void {
		this.confirm(settings);
	}

	/** Fills the device lists with a listing that came in after the form was opened. Each list
	 * shows the device the profile names for it — a pick of the user on its way, else the one
	 * saved — as soon as the listing has it: a device that was gone is back, and is selected
	 * again unless the user chose another meanwhile. A listing of an opening that ended is
	 * ignored, and so is one for a form that is closed. */
	public updateDevices(devices: readonly AudioDeviceInfo[], expectedGeneration?: number): void {
		if (!this.isOpen || (expectedGeneration !== undefined && expectedGeneration !== this.openGeneration)) return;
		this.showDevices(devices);
		this.devicesNotice.hidden = true;
	}

	/** Says that the devices could not be listed, for the opening that asked: the lists keep
	 * what they have, the section says so, and the user can ask again (`onRetryDevices`). */
	public devicesFailed(expectedGeneration: number): void {
		if (!this.isOpen || expectedGeneration !== this.openGeneration) return;
		this.devicesNotice.hidden = false;
	}

	/** Fills the two lists, and has each show the device the profile names for it: a device
	 * picked here and not saved yet, else the one saved. A device the listing does not have is
	 * not given up — the system default, or none, stands in for it on the list alone — and is
	 * selected again by a listing that has it. What stands in is not the profile's: the lists
	 * write nothing but a click, so only a pick of the user replaces the device that was saved. */
	private showDevices(devices: readonly AudioDeviceInfo[]): void {
		this.listedDevices = devices;
		loadDeviceDropdowns(this.mainDeviceElement, this.secondaryDeviceElement, devices);
		selectDevices(this.mainDeviceElement, this.secondaryDeviceElement, {
			mainDevice: this.shown("mainDevice"),
			secondaryDevice: this.shown("secondaryDevice"),
		});
	}

	/** Shows the settings as they are: what is saved, and over it what changed here and is not
	 * saved yet — a write the form was left in the middle of. Filling writes nothing. */
	public open(settings: ISettingsData, devices: readonly AudioDeviceInfo[], languages: readonly LanguageInfo[]): void {
		this.openGeneration++;
		this.isOpen = true;
		this.languages = languages;
		if (this.writer.confirmed === null) this.confirm(settings);

		this.loadLanguages(languages, this.shown("locale"));
		this.fillThemes(this.shown("theme"));
		this.showDevices(devices);
		this.devicesNotice.hidden = true;
		this.mainVolumeElement.value = this.shown("mainDeviceVolume");
		this.secondaryVolumeElement.value = this.shown("secondaryDeviceVolume");

		const quickActionKeys = this.writer.quickActionKeys();
		for (const name of actionNames) this.quickActionRecorders.get(name)!.keys = quickActionKeys[name] ?? [];
		this.pttRecorder.keys = this.shown("pttKeys");
		this.fillWindowDropdowns();
		this.startLoginToggler.isOn = this.shown("startOnWindowsLogin");
		this.startMinimizedToggler.isOn = this.shown("startMinimizedToTray");
		this.startMinimizedToggler.disabled = !this.shown("startOnWindowsLogin");
		this.processKeysOnReleaseToggler.isOn = this.shown("processKeysOnRelease");
		void this.refreshFolders();
		this.fillUpdatesInterval();
		this.showUpdates(this.shown("updates"));

		void this.loadZoom();
	}

	//#region Layout

	private build(): void {
		const header = document.createElement("div");
		header.classList.add("settings-header");
		this.backButton = document.createElement("button");
		this.backButton.type = "button";
		this.backButton.classList.add("settings-back");
		const backIcon = document.createElement("i");
		backIcon.innerText = "arrow_back";
		this.titleElement = document.createElement("h1");
		this.backButton.append(backIcon, document.createElement("span"));
		header.append(this.backButton, this.titleElement);

		const body = document.createElement("div");
		body.classList.add("settings-body");

		// Language and theme. Both are saved as they are picked: the language changes the
		// interface over once the backend confirmed the save, the theme from the pick on.
		const languageSection = this.createSection(body, "settings.appearance");
		this.addLabel(languageSection, "settings.language.label");
		this.languageElement = new Dropdown();
		languageSection.append(this.languageElement);
		this.addLabel(languageSection, "settings.theme");
		this.themeElement = new Dropdown();
		languageSection.append(this.themeElement);

		// Devices. A label is followed by its control: two labels in a row sit on one line.
		const deviceSection = this.createSection(body, "devices.title");
		// Said at the head of the section when the devices could not be listed: the lists keep what
		// they have, and the button asks for them again.
		this.devicesNotice = document.createElement("div");
		this.devicesNotice.classList.add("settings-notice");
		this.devicesNotice.hidden = true;
		this.devicesNoticeText = document.createElement("span");
		this.devicesRetryButton = document.createElement("button");
		this.devicesRetryButton.type = "button";
		this.devicesRetryButton.classList.add("settings-notice-retry");
		this.devicesNotice.append(this.devicesNoticeText, this.devicesRetryButton);
		deviceSection.append(this.devicesNotice);
		this.addLabel(deviceSection, "devices.main");
		this.mainDeviceElement = new Dropdown();
		deviceSection.append(this.mainDeviceElement);
		this.addLabel(deviceSection, "devices.mainVolume");
		this.mainVolumeElement = this.createVolumeSlider();
		deviceSection.append(this.mainVolumeElement);
		this.addLabel(deviceSection, "devices.secondary");
		this.secondaryDeviceElement = new Dropdown();
		deviceSection.append(this.secondaryDeviceElement);
		this.addLabel(deviceSection, "devices.secondaryVolume");
		this.secondaryVolumeElement = this.createVolumeSlider();
		deviceSection.append(this.secondaryVolumeElement);

		// Hotkeys
		const hotkeySection = this.createSection(body, "settings.hotkeys");
		// A whole phrase per row: a translated name is never combined with a translated prefix.
		for (const name of actionNames) {
			const recorder = new KeyRecorder();
			this.quickActionRecorders.set(name, recorder);
			// What the recording heard is saved now: whether it may stay is said now too, not
			// at a save.
			recorder.onRecorded.addHandler(({ keys, previousKeys }: KeysRecordedArgs) => {
				void this.resolveQuickActionRecorded(name, recorder, keys, previousKeys);
			});
			recorder.onClear.addHandler(() => { this.save({ quickActionKeys: { [name]: [] } }); });
			this.addLabel(hotkeySection, actionHotkeyMessageKeys[name]);
			hotkeySection.append(recorder);
		}
		this.pttRecorder = new KeyRecorder();
		this.addLabel(hotkeySection, "settings.ptt");
		hotkeySection.append(this.pttRecorder);

		// Behavior. What starting with Windows is, and what the two buttons of the title bar
		// do: a flag each of the starting, and a list each of the buttons.
		const behaviorSection = this.createSection(body, "settings.behavior");
		const start = document.createElement("div");
		start.classList.add("settings-close");
		this.startLoginToggler = this.createToggler("settings.startOnLogin");
		this.startMinimizedToggler = this.createToggler("settings.startMinimized");
		start.append(this.startLoginToggler, this.startMinimizedToggler);
		behaviorSection.append(start);
		this.addLabel(behaviorSection, "settings.minimizeAction");
		this.minimizeDropdown = new Dropdown();
		behaviorSection.append(this.minimizeDropdown);
		this.addLabel(behaviorSection, "settings.closeAction");
		this.closeDropdown = new Dropdown();
		behaviorSection.append(this.closeDropdown);
		// What hiding in the tray means, under the list of the ×: the application goes on,
		// and the way out is the menu of the tray, Alt+F4 or the close of the system.
		this.closeHintElement = document.createElement("p");
		this.closeHintElement.classList.add("settings-hint");
		this.labels.push({ element: this.closeHintElement, key: "settings.closeAction.hint" });
		behaviorSection.append(this.closeHintElement);
		this.processKeysOnReleaseToggler = this.createToggler("settings.processKeysOnRelease");
		behaviorSection.append(this.processKeysOnReleaseToggler);

		// Folders. A row per folder: its path, and the ways to open it — the sounds are moved
		// only through the dialog the other two buttons of their row open
		// (`docs/roadmaps/10-folders.md`).
		const foldersSection = this.createSection(body, "settings.folders");
		this.addLabel(foldersSection, "settings.folders.configDir");
		const configRow = document.createElement("div");
		configRow.classList.add("settings-folder");
		this.configDirElement = document.createElement("span");
		this.configDirElement.classList.add("settings-folder-path");
		const configButtons = document.createElement("div");
		configButtons.classList.add("settings-folder-buttons");
		configButtons.append(this.folderButton("settings.folders.open", () => { void this.runFolderAction(window.actions.openConfigFolder()); }));
		configRow.append(this.configDirElement, configButtons);
		foldersSection.append(configRow);

		this.addLabel(foldersSection, "settings.folders.soundsDir");
		const soundsRow = document.createElement("div");
		soundsRow.classList.add("settings-folder");
		this.soundsDirElement = document.createElement("span");
		this.soundsDirElement.classList.add("settings-folder-path");
		const soundsButtons = document.createElement("div");
		soundsButtons.classList.add("settings-folder-buttons");
		soundsButtons.append(
			this.folderButton("settings.folders.open", () => { void this.runFolderAction(window.actions.openSoundsFolder()); }),
			this.folderButton("settings.folders.change", () => { void this.changeSoundsFolder(); }),
			this.resetSoundsButton = this.folderButton("settings.folders.reset", () => { this.openSoundsTransfer(null); }),
		);
		soundsRow.append(this.soundsDirElement, soundsButtons);
		foldersSection.append(soundsRow);

		// Zoom
		const zoomSection = this.createSection(body, "settings.zoom");
		this.zoomElement = new Slider(value => `${new Intl.NumberFormat(getLocale(), { maximumFractionDigits: 1 }).format(value)}×`, 2);
		this.zoomElement.step = 0.1;
		this.zoomElement.min = 0.2;
		this.zoomElement.max = 2;
		this.zoomElement.value = 1;
		this.zoomHintElement = document.createElement("p");
		this.zoomHintElement.classList.add("settings-hint");
		zoomSection.append(this.zoomElement, this.zoomHintElement);

		// The update checks (`docs/roadmaps/09-updates.md`): two independent switches and the
		// interval of the periodic one. The section is saved whole, every change as it is made.
		const updatesSection = this.createSection(body, "settings.updates");
		this.updatesStartupToggler = this.createToggler("settings.updates.startupCheck");
		updatesSection.append(this.updatesStartupToggler);
		this.updatesPeriodicToggler = this.createToggler("settings.updates.periodicCheck");
		updatesSection.append(this.updatesPeriodicToggler);
		this.addLabel(updatesSection, "settings.updates.interval.label");
		this.updatesIntervalElement = new Dropdown();
		updatesSection.append(this.updatesIntervalElement);
		this.updatesIntervalHintElement = document.createElement("p");
		this.updatesIntervalHintElement.classList.add("settings-hint");
		this.labels.push({ element: this.updatesIntervalHintElement, key: "settings.updates.interval.hint" });
		updatesSection.append(this.updatesIntervalHintElement);

		this.append(header, body);

		this.backButton.addEventListener("click", () => this.close());
		document.addEventListener("keyup", this.handleKeyUp);

		// Everything here is saved the moment it is changed, and only then: the controls say
		// nothing when the form fills them (`open`, `followConfirmed`, `restore`).
		const picked = (dropdown: Dropdown, field: "locale" | "theme" | "mainDevice" | "secondaryDevice"): void => {
			dropdown.onSelectedItem.addHandler(item => {
				if (item) this.save({ [field]: item.value });
			});
		};
		picked(this.languageElement, "locale");
		picked(this.themeElement, "theme");
		picked(this.mainDeviceElement, "mainDevice");
		picked(this.secondaryDeviceElement, "secondaryDevice");
		// The devices could not be listed. Asked again, the notice goes at once, and comes back
		// if the listing fails again.
		this.labels.push({ element: this.devicesNoticeText, key: "devices.loadFailed" });
		this.labels.push({ element: this.devicesRetryButton, key: "devices.tryAgain" });
		this.devicesRetryButton.addEventListener("click", () => {
			this.devicesNotice.hidden = true;
			this._retryDevices.raise();
		});
		// The theme goes over the window from the pick on: it is what the field shows now, and
		// is saved as that.
		this.themeElement.onSelectedItem.addHandler(() => { this.showTheme(); });
		// The flag of a minimized start can be set while the launch with Windows is on, and
		// only then: it follows the first flag at once, without waiting for the save — which,
		// refused, puts both back (`restore`). What it is stays as it was: nothing is written
		// over it while it cannot be set.
		this.startLoginToggler.onToggle.addHandler(toggler => {
			this.startMinimizedToggler.disabled = !toggler.isOn;
			this.save({ startOnWindowsLogin: toggler.isOn });
		});
		this.startMinimizedToggler.onToggle.addHandler(toggler => { this.save({ startMinimizedToTray: toggler.isOn }); });
		// The two lists of the title bar: of the "−", whether the window stays on the taskbar
		// or goes to the tray; of the ×, whether the tray it is or the end of the application.
		this.minimizeDropdown.onSelectedItem.addHandler(item => {
			if (item) this.save({ minimizeToTaskbar: item.value === "taskbar" });
		});
		this.closeDropdown.onSelectedItem.addHandler(item => {
			if (item) this.save({ closeAction: item.value as CloseAction });
		});
		this.processKeysOnReleaseToggler.onToggle.addHandler(toggler => { this.save({ processKeysOnRelease: toggler.isOn }); });

		// The devices hear the volume while the slider moves, like the popup of the panel; the
		// value is saved when the move is over — by the pointer, or by a key of the keyboard,
		// which ends each of its steps.
		this.mainVolumeElement.onInput.addHandler(slider => window.actions.setDeviceVolumeLive("main", slider.value));
		this.secondaryVolumeElement.onInput.addHandler(slider => window.actions.setDeviceVolumeLive("secondary", slider.value));
		this.mainVolumeElement.onValueChange.addHandler(slider => { this.save({ mainDeviceVolume: slider.value }); });
		this.secondaryVolumeElement.onValueChange.addHandler(slider => { this.save({ secondaryDeviceVolume: slider.value }); });

		// The push-to-talk keys are no trigger hotkey: they run into nothing, and are saved as
		// recorded, and as cleared.
		this.pttRecorder.onRecorded.addHandler(({ keys }: KeysRecordedArgs) => {
			console.info("[rec-debug] pttRecorder.onRecorded", keys);
			this.save({ pttKeys: keys });
		});
		this.pttRecorder.onClear.addHandler(() => { this.save({ pttKeys: [] }); });

		// The zoom is the webview's own: it changes as the slider is let go. `handleZoomFactorChanged`
		// saves what it became, from the slider or from the shortcuts alike.
		this.zoomElement.onValueChange.addHandler(slider => window.actions.zoomSet(slider.value));

		// The update checks: each change is saved at once, as the whole section — the backend
		// replaces the key it is sent under, so a partial one would lose the rest. The interval
		// is settable while the periodic check is on, and keeps its value while it is off.
		this.updatesStartupToggler.onToggle.addHandler(toggler => {
			this.saveUpdates({ startupCheckEnabled: toggler.isOn });
		});
		this.updatesPeriodicToggler.onToggle.addHandler(toggler => {
			this.updatesIntervalElement.disabled = !toggler.isOn;
			this.saveUpdates({ periodicCheckEnabled: toggler.isOn });
		});
		this.updatesIntervalElement.onSelectedItem.addHandler(item => {
			if (item) this.saveUpdates({ checkIntervalDays: item.value as number });
		});
	}

	/** The interval of the periodic check, said in the language of the interface: rebuilt
	 * whenever it changes, with the choice kept. */
	private fillUpdatesInterval(): void {
		const selected = (this.updatesIntervalElement.selectedItem?.value as number | undefined)
			?? this.shown("updates").checkIntervalDays;
		this.updatesIntervalElement.clearItems();
		const days = Array.from(
			{ length: UPDATES_MAX_INTERVAL_DAYS - UPDATES_MIN_INTERVAL_DAYS + 1 },
			(_, index) => UPDATES_MIN_INTERVAL_DAYS + index,
		);
		this.updatesIntervalElement.addItems(
			...days.map(day => new DropdownItem(plural("settings.updates.interval.days", day), day)),
		);
		this.updatesIntervalElement.selectItemWithValue(selected);
	}

	/** Shows the schedule of the update checks as it is held. Writes nothing. */
	private showUpdates(updates: UpdateSettings): void {
		this.updatesStartupToggler.isOn = updates.startupCheckEnabled;
		this.updatesPeriodicToggler.isOn = updates.periodicCheckEnabled;
		this.updatesIntervalElement.disabled = !updates.periodicCheckEnabled;
		this.updatesIntervalElement.selectItemWithValue(updates.checkIntervalDays);
	}

	/** Saves a change of the update schedule: the section as it is held now, with the change
	 * over it, for the backend replaces the key it is sent under. */
	private saveUpdates(change: Partial<UpdateSettings>): void {
		this.save({ updates: { ...this.shown("updates"), ...change } });
	}

	/** A section of the form, under its title. */
	private createSection(body: HTMLElement, title: MessageKey): HTMLElement {
		const section = document.createElement("div");
		section.classList.add("settings-section");
		body.append(section);
		this.addSectionTitle(section, title);
		return section;
	}

	private addSectionTitle(section: HTMLElement, key: MessageKey): void {
		const title = document.createElement("h2");
		title.classList.add("settings-section-title");
		section.append(title);
		this.labels.push({ element: title, key });
	}

	/** The label of a control, under the key of its message. */
	private addLabel(section: HTMLElement, key: MessageKey): void {
		const label = Modal.getLabel("");
		section.append(label);
		this.labels.push({ element: label, key });
	}

	private createVolumeSlider(): Slider {
		const slider = new Slider(Utils.volumeLabelGenerator, 1);
		slider.max = 1;
		slider.step = 0.01;
		return slider;
	}

	/** A toggler whose label is the message of its `text` attribute: it follows the language. */
	private createToggler(key: MessageKey): Toggler {
		const toggler = new Toggler(t(key));
		toggler.setAttribute("text", key);
		return toggler;
	}

	/** The two lists of the window, said in the language of the interface: rebuilt whenever
	 * it changes, with the choices kept. To call once the settings are known — the form is
	 * open, or was told of them. */
	private fillWindowDropdowns(): void {
		this.minimizeDropdown.clearItems();
		this.minimizeDropdown.addItems(
			new DropdownItem(t("settings.minimize.taskbar"), "taskbar"),
			new DropdownItem(t("settings.minimize.tray"), "tray"),
		);
		this.minimizeDropdown.selectItemWithValue(this.shown("minimizeToTaskbar") ? "taskbar" : "tray");
		this.closeDropdown.clearItems();
		this.closeDropdown.addItems(
			new DropdownItem(t("settings.close.tray"), "tray"),
			new DropdownItem(t("settings.close.exit"), "exit"),
		);
		this.closeDropdown.selectItemWithValue(this.shown("closeAction"));
	}

	/** What each list shows, as the fields are held: the answers by the values of the items. */
	private showMinimize(taskbar: boolean): void {
		this.minimizeDropdown.selectItemWithValue(taskbar ? "taskbar" : "tray");
	}

	private showClose(action: CloseAction): void {
		this.closeDropdown.selectItemWithValue(action);
	}

	/** The two themes, said in the language of the interface: rebuilt whenever it changes,
	 * with the choice kept. */
	private fillThemes(selected: Theme): void {
		const labels: Record<Theme, MessageKey> = {
			dark: "settings.theme.dark",
			light: "settings.theme.light",
		};
		this.themeElement.clearItems();
		this.themeElement.addItems(
			...themes.map(theme => new DropdownItem(t(labels[theme]), theme)),
		);
		this.themeElement.selectItemWithValue(selected);
	}

	//#endregion

	//#region The settings as the form holds them

	/** Tells the settings as the backend has them. */
	private confirm(settings: ISettingsData): void {
		this.loadedSettings = settings;
		this.writer.confirm(settings);
	}

	/** What a field is to show: what changed here and is not saved yet, or what is saved. */
	private shown<K extends SettingsField>(field: K): ISettingsData[K] {
		return this.writer.pendingValue(field) ?? this.loadedSettings[field];
	}

	/** Saves the change now. A refusal is said and undone by `handleRefused`. */
	private save(change: SettingsChange): void {
		void this.writer.push(change);
	}

	/** Colors the window with the theme the form shows for the field: a pick of the form on
	 * its way, else what is saved. It is the form that does this, from the pick, from a telling
	 * of the settings and from putting a refused pick back, so the window never shows another
	 * theme than the list says. */
	private showTheme(): void {
		applyTheme(this.shown("theme"));
	}

	//#endregion

	//#region Loading

	private loadLanguages(languages: readonly LanguageInfo[], saved: Locale): void {
		this.languageElement.clearItems();
		// Both always in their own language, in the order the backend lists them.
		for (const language of languages) {
			this.languageElement.addItem(new DropdownItem(language.name, language.locale));
		}
		// A saved language the backend no longer offers is still shown, by its code.
		if (!languages.some(language => language.locale === saved)) {
			this.languageElement.addItem(new DropdownItem(saved, saved));
		}
		this.languageElement.selectItemWithValue(saved);
	}

	//#region The folders

	/** A button of a folder row, said in the language of the interface and said again when it
	 * changes. */
	private folderButton(key: MessageKey, onclick: () => void): HTMLButtonElement {
		const button = document.createElement("button");
		button.type = "button";
		button.addEventListener("click", onclick);
		this.labels.push({ element: button, key });
		return button;
	}

	/** The folders as they are now: their paths, and whether the sounds are somewhere but the
	 * standard folder — what the reset is about. Asked for when the form opens, when the
	 * sounds moved somewhere else, and when the dialog of the transfer went away. */
	private async refreshFolders(): Promise<void> {
		let info: StorageInfo;
		try {
			info = await window.actions.getStorageInfo();
		} catch (error) {
			// The paths are said in the log, not in a dialog: the section shows what it has,
			// and the actions it opens say what went wrong when they are used.
			console.warn(describeCommandError(error));
			return;
		}
		this.storageInfo = info;
		this.configDirElement.textContent = info.configDir;
		this.soundsDirElement.textContent = info.soundsDir;
		this.resetSoundsButton.disabled = info.isDefaultSoundsDir;
	}

	/** An action of the folders that asks the system — the file manager, the folder dialog —
	 * and whose refusal is said. What the action answers comes back; a refusal comes back as
	 * `undefined`, said about already. */
	private async runFolderAction<T>(action: Promise<T>): Promise<T | undefined> {
		try {
			return await action;
		} catch (error) {
			void this.say(presentCommandError(error, t("errors.storage.transferFailed")));
			return undefined;
		}
	}

	/** «Change…»: a folder picked in the dialog of the system is where the sounds would go —
	 * the dialog of the transfer takes it from here. Nothing picked leaves everything as it
	 * was. */
	private async changeSoundsFolder(): Promise<void> {
		const picked = await this.runFolderAction(window.actions.browseFolder());
		if (!picked || !this.isOpen) return;
		this.openSoundsTransfer(picked);
	}

	/** The dialog of the transfer, for the folder picked, or for the standard one on a reset.
	 * While it is up, the form does not answer Escape: the first one answers the dialog alone.
	 * Gone, the folders are asked for again: the move may have said them otherwise. */
	private openSoundsTransfer(target: string | null): void {
		this.saying = true;
		const dialog = new SoundsTransferModal(target);
		void dialog.open().finally(() => {
			this.saying = false;
			void this.refreshFolders();
		});
	}

	private async loadZoom(): Promise<void> {
		const factor = await window.actions.zoomGet();
		if (this.isOpen) this.zoomElement.value = factor;
	}

	private updateTexts(): void {
		this.titleElement.textContent = t("settings.title");
		this.backButton.lastElementChild!.textContent = t("settings.back");
		for (const { element, key } of this.labels) element.textContent = t(key);
		// The themes are said in the language shown now; the choice is kept. The flags of a
		// close are togglers, whose text follows the language by itself.
		const theme = (this.themeElement.selectedItem?.value as Theme | undefined)
			?? this.loadedSettings?.theme ?? "dark";
		this.fillThemes(theme);
		// Of the device lists, "Default" and "None" are messages, and the device names are the
		// system's: the lists are said again as they were listed last, with the choice kept.
		// The two lists of the window are messages all through, said again the same way.
		if (this.isOpen) {
			this.showDevices(this.listedDevices);
			this.fillWindowDropdowns();
			this.fillUpdatesInterval();
		}
		// The keys are built as nodes: the message only says where they go.
		this.zoomHintElement.replaceChildren(tDom("settings.zoom.hint", {
			ctrl: keyCap("Ctrl"), plus: keyCap("+"), minus: keyCap("−"), zero: keyCap("0"),
		}));
	}

	//#endregion

	//#region Leaving

	/** Puts the form away. Nothing is undone: what changed here is saved, or on its way. */
	public close(): void {
		if (!this.isOpen) return;
		this.openGeneration++;
		this.isOpen = false;
		this.stopRecording();
		this._closed.raise();
	}

	private stopRecording(): void {
		for (const recorder of [this.pttRecorder, ...this.quickActionRecorders.values()]) recorder.stop();
	}

	//#endregion

	//#region What the backend says

	private handleSettingsChanged = (settings: ISettingsData): void => {
		const before = this.writer.confirmed;
		this.confirm(settings);
		// The theme saved elsewhere goes over the window now, closed or open. A pick of the form
		// not saved yet stays what the window shows: it is the user's, and on its way.
		this.showTheme();
		// Open, the form follows what changed elsewhere — but not a field with a change of its own
		// not saved yet: that one is what the user wants, and is on its way.
		if (this.isOpen && before !== null) this.followConfirmed(before, settings);
	};

	/** Brings the fields that changed between two tellings of the settings in line with the
	 * newer one. Filling writes nothing. */
	private followConfirmed(before: ISettingsData, after: ISettingsData): void {
		const free = (field: SettingsField): boolean => differs(before[field], after[field]) && !this.writer.isPending(field);
		if (free("locale") && !this.languageElement.selectIfFound(item => item.value === after.locale)) {
			this.loadLanguages(this.languages, after.locale);
		}
		if (free("theme")) this.themeElement.selectItemWithValue(after.theme);
		if (free("mainDevice")) selectDevice(this.mainDeviceElement, DEFAULT_DEVICE_ID, after.mainDevice);
		if (free("secondaryDevice")) selectDevice(this.secondaryDeviceElement, NO_DEVICE_ID, after.secondaryDevice);
		if (free("mainDeviceVolume")) this.mainVolumeElement.value = after.mainDeviceVolume;
		if (free("secondaryDeviceVolume")) this.secondaryVolumeElement.value = after.secondaryDeviceVolume;
		if (free("closeAction")) this.showClose(after.closeAction);
		if (free("minimizeToTaskbar")) this.showMinimize(after.minimizeToTaskbar);
		if (free("startOnWindowsLogin")) {
			this.startLoginToggler.isOn = after.startOnWindowsLogin;
			this.startMinimizedToggler.disabled = !after.startOnWindowsLogin;
		}
		if (free("startMinimizedToTray")) this.startMinimizedToggler.isOn = after.startMinimizedToTray;
		if (free("processKeysOnRelease")) this.processKeysOnReleaseToggler.isOn = after.processKeysOnRelease;
		// The folder the sounds are in is no field of the form: what the transfer said of it
		// is asked for again, for the paths and the reset to say what is now.
		if (before.soundsLocation !== after.soundsLocation) void this.refreshFolders();
		if (free("pttKeys")) this.pttRecorder.keys = after.pttKeys;
		if (free("updates")) this.showUpdates(after.updates);
		for (const name of actionNames) {
			if (sameKeys(before.quickActionKeys[name], after.quickActionKeys[name]) || this.writer.isPending("quickActionKeys", name)) continue;
			this.quickActionRecorders.get(name)!.keys = actionKeys(after, name);
		}
	}

	/** A write was refused: said, and each field it carried goes back to what is saved — unless
	 * the user changed it again since, in which case the newer change is on its way. */
	private handleRefused = ({ patch, error }: SettingsRefusal): void => {
		void this.say(presentCommandError(error, t("errors.settings.saveFailed")));
		for (const [field, value] of Object.entries(patch)) {
			if (field === "quickActionKeys") this.restoreQuickActions(value as Partial<Record<ActionName, number[]>>);
			else if (!this.writer.isPending(field as SettingsField)) this.restore(field as SettingsField, value);
		}
	};

	/** Puts the field back to what is saved, when it still shows the value the refused write carried. */
	private restore(field: SettingsField, refused: unknown): void {
		const saved = this.loadedSettings[field];
		const shown = this.heldByControls()[field];
		if (differs(shown, refused)) return;
		this.show(field, saved);
	}

	/** What each field shows right now, read from its control. */
	private heldByControls(): Record<SettingsField, unknown> {
		const device = (dropdown: Dropdown): unknown => dropdown.selectedItem?.value;
		return {
			locale: device(this.languageElement),
			theme: device(this.themeElement),
			mainDevice: device(this.mainDeviceElement),
			secondaryDevice: device(this.secondaryDeviceElement),
			mainDeviceVolume: this.mainVolumeElement.value,
			secondaryDeviceVolume: this.secondaryVolumeElement.value,
			pttKeys: this.pttRecorder.keys,
			closeAction: (this.closeDropdown.selectedItem?.value as CloseAction | undefined)
				?? this.loadedSettings.closeAction,
			minimizeToTaskbar: this.minimizeDropdown.selectedItem?.value === "taskbar",
			startOnWindowsLogin: this.startLoginToggler.isOn,
			startMinimizedToTray: this.startMinimizedToggler.isOn,
			processKeysOnRelease: this.processKeysOnReleaseToggler.isOn,
			zoomFactor: this.zoomElement.value,
			updates: {
				startupCheckEnabled: this.updatesStartupToggler.isOn,
				periodicCheckEnabled: this.updatesPeriodicToggler.isOn,
				checkIntervalDays: (this.updatesIntervalElement.selectedItem?.value as number | undefined)
					?? this.loadedSettings.updates.checkIntervalDays,
			},
		};
	}

	/** Makes the control of the field show the value. Writes nothing. */
	private show(field: SettingsField, value: ISettingsData[SettingsField]): void {
		switch (field) {
			case "locale": this.languageElement.selectItemWithValue(value as Locale); break;
			case "theme":
				this.themeElement.selectItemWithValue(value as Theme);
				applyTheme(value as Theme);
				break;
			// A device the listing does not have shows what stands in for it, as on any fill.
			case "mainDevice": selectDevice(this.mainDeviceElement, DEFAULT_DEVICE_ID, value as string); break;
			case "secondaryDevice": selectDevice(this.secondaryDeviceElement, NO_DEVICE_ID, value as string); break;
			case "mainDeviceVolume": this.mainVolumeElement.value = value as number; break;
			case "secondaryDeviceVolume": this.secondaryVolumeElement.value = value as number; break;
			case "pttKeys": this.pttRecorder.keys = value as number[]; break;
			case "closeAction": this.showClose(value as CloseAction); break;
			case "minimizeToTaskbar": this.showMinimize(value as boolean); break;
			case "startOnWindowsLogin":
				this.startLoginToggler.isOn = value as boolean;
				this.startMinimizedToggler.disabled = !(value as boolean);
				break;
			case "startMinimizedToTray": this.startMinimizedToggler.isOn = value as boolean; break;
			case "processKeysOnRelease": this.processKeysOnReleaseToggler.isOn = value as boolean; break;
			// The zoom is the webview's own scale: it goes back the way it changed, and the
			// telling of it brings the slider in line.
			case "zoomFactor": window.actions.zoomSet(this.loadedSettings.zoomFactor ?? defaultZoom); break;
			case "updates": this.showUpdates(value as UpdateSettings); break;
		}
	}

	/** Puts the quick actions a refused write carried back to what is saved, each unless the
	 * user changed it again since. */
	private restoreQuickActions(refused: Partial<Record<ActionName, number[]>>): void {
		for (const name of actionNames) {
			const recorder = this.quickActionRecorders.get(name)!;
			if (this.writer.isPending("quickActionKeys", name) || !sameKeys(recorder.keys, refused[name])) continue;
			recorder.keys = actionKeys(this.loadedSettings, name);
		}
	}

	/** The window is about to go away: everything not saved yet is written, and the shell is
	 * answered under the number it asked with. */
	private handleFlushRequested = (request: number): void => {
		const answered = (): void => window.actions.flushCompleted(request);
		void this.writer.flush().then(answered, answered);
	};

	//#endregion

	// Handlers

	/** A recording ended and the field of a quick action holds what it heard: what else holds
	 * the combination says whether it is saved. The quick actions as the form has them count
	 * in: what changed here and is not saved yet binds, as far as the conflicts go. */
	private async resolveQuickActionRecorded(name: ActionName, recorder: KeyRecorder, keys: number[], previousKeys: number[]): Promise<void> {
		console.info("[rec-debug] resolveQuickActionRecorded", { name, keys, previousKeys });
		const opening = this.openGeneration;
		const conflicts = await findHotkeyConflicts(keys, { kind: "quickAction", action: name }, this.writer.quickActionKeys());
		if (conflicts.length === 0) {
			this.save({ quickActionKeys: { [name]: keys } });
			return;
		}

		const choice = await this.askAboutConflicts(keys, conflicts);
		// Left, and maybe filled again, while the question was up: the recording is not kept.
		if (choice === "cancel" || opening !== this.openGeneration) {
			recorder.keys = previousKeys;
			return;
		}
		if (choice === "keep") {
			this.save({ quickActionKeys: { [name]: keys } });
			return;
		}

		// "Reassign". The quick actions give their binding up in the same write as the one that
		// takes the combination in. What sits outside the settings is cleared once the
		// combination is the action's as saved — never before, and never when the write that
		// was to make it so was refused.
		const change: Partial<Record<ActionName, number[]>> = { [name]: keys };
		const outside: Exclude<HotkeyOwner, { kind: "quickAction" }>[] = [];
		for (const owner of conflicts) {
			if (owner.kind === "quickAction") change[owner.action] = [];
			else outside.push(owner);
		}
		const written: Promise<void> = this.writer.push({ quickActionKeys: change });
		// A refusal is said by the form (`handleRefused`), not here.
		void written.then(() => this.clearOutside(name, keys, outside), () => this.clearOutside(name, keys, outside));
	}

	/** Clears the bindings outside the settings that hold the combination, once the settings
	 * say it is the action's: after the write that bound it, whether the change was refused in
	 * its other fields or not. */
	private async clearOutside(name: ActionName, keys: number[], outside: Exclude<HotkeyOwner, { kind: "quickAction" }>[]): Promise<void> {
		if (outside.length === 0) return;
		const confirmed = this.writer.confirmed;
		if (confirmed === null || !sameKeys(actionKeys(confirmed, name), keys)) return;
		try {
			await applyReassignments(outside);
		} catch (error) {
			void this.say(presentCommandError(error, t("errors.library.saveFailed")));
		}
	}

	/** Asks what becomes of the bindings the combination is taken by. While the question is up,
	 * the form does not answer Escape: the first one goes to the dialog alone, as "Cancel". */
	private async askAboutConflicts(keys: number[], conflicts: HotkeyOwner[]): Promise<ConflictChoice> {
		this.resolvingConflict = true;
		try {
			return await new HotkeyConflictModal(keys, conflicts).ask();
		} finally {
			this.resolvingConflict = false;
		}
	}

	private handleKeyUp = (e: KeyboardEvent): void => {
		// Escape leaves the form, unless a hotkey is being recorded (Escape may be part of it),
		// or a dialog is open on top of it — a conflict, or one of the form's own: the first
		// one goes to the dialog alone.
		if (e.key === "Escape" && this.isOpen && !this.isRecording() && !this.resolvingConflict && !this.saying) this.close();
	};

	private isRecording(): boolean {
		return this.pttRecorder.isRecording || [...this.quickActionRecorders.values()].some(recorder => recorder.isRecording);
	}

	private handleZoomFactorChanged = (factor: number): void => {
		this.zoomElement.value = factor;
		// Saved like any other setting, as the slider steps: the window is made again with it.
		this.save({ zoomFactor: Math.round(factor * 100) / 100 });
	};

	/** Says what went wrong in a dialog of the form's own, in the language still shown. While
	 * it is open, the first Escape answers the dialog alone. */
	private say(text: string): Promise<void> {
		const dialog = new MessageModal(t("settings.title"), text, true);
		this.saying = true;
		return dialog.open().finally(() => { this.saying = false; });
	}
}
