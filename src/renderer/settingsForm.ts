/**
 * The settings, on a tab of their own (`ms-settings`).
 *
 * The command under the list of groups opens the form in place of the soundboard
 * (`renderer/index.ts`), and "Back" returns to it. What the form shows is a draft until
 * "Save": closing it without saving leaves everything as it was. The language is saved like
 * any other setting; the interface changes over once the backend confirmed the save, without
 * the window being reloaded (`docs/roadmaps/004-localization.md` of the fork).
 *
 * The zoom is not a setting: it is the webview's own scale, applied as the slider moves.
 */

import { bindLanguage, getLocale, t, tDom, type LanguageInfo, type Locale, type MessageKey } from "../i18n";
import { Event, ExposedEvent } from "../shared/events";
import { KeysRecordedArgs } from "../shared/interfaces";
import type { AudioDeviceInfo, CloseAction, ISettingsData, OptionalSettings, Theme } from "../shared/models/dataInterfaces";
import { themes } from "../shared/models/dataInterfaces";
import { actionHotkeyMessageKeys, actionKeys, actionNames, type ActionName } from "../shared/quickActions";
import { Dropdown, FileSelector, KeyRecorder, Slider, Toggler } from "./elements";
import { DropDownItem as DropdownItem } from "./elements/dropdown";
import { HotkeyConflictModal, MessageModal, Modal } from "./modals";
import { presentCommandError } from "../ipc/commandError";
import { DEFAULT_DEVICE_ID, NO_DEVICE_ID, loadDeviceDropdowns, selectDevices } from "./util/devices";
import { applyReassignments, findHotkeyConflicts, HotkeyOwner } from "./util/hotkeyConflicts";
import Utils, { keyCap } from "./util/utils";
import { applyTheme } from "./util/theme";

export default class SettingsForm extends HTMLElement {
	private languageElement!: Dropdown;
	private themeElement!: Dropdown;
	private mainDeviceElement!: Dropdown;
	private secondaryDeviceElement!: Dropdown;
	private mainVolumeElement!: Slider;
	private secondaryVolumeElement!: Slider;
	private readonly quickActionRecorders = new Map<ActionName, KeyRecorder>();
	private pttRecorder!: KeyRecorder;
	private closeActionElement!: Dropdown;
	private minimizeToTaskbarToggler!: Toggler;
	private processKeysOnReleaseToggler!: Toggler;
	private soundsLocationElement!: FileSelector;
	private zoomElement!: Slider;
	private zoomHintElement!: HTMLParagraphElement;

	private titleElement!: HTMLHeadingElement;
	private backButton!: HTMLButtonElement;
	private closeButton!: HTMLButtonElement;
	private saveButton!: HTMLButtonElement;
	/** The labels above the controls, translated again when the language changes. */
	private readonly labels: Array<{ element: HTMLElement, key: MessageKey }> = [];
	private detachLanguage: (() => void) | null = null;

	private isOpen = false;
	// Incremented when the form opens or closes: a delayed listing of the devices is from
	// the opening that asked for it, and is dropped when it belongs to one that ended.
	private openGeneration = 0;
	private saving = false;
	/** What was saved when the form was filled: a device that is gone falls back on it. */
	private loadedSettings!: ISettingsData;
	/** The bindings a "Reassign" in a conflict dialog named, by the field that recorded over
	 * them, to clear once this form saves. While it does not, nothing outside the form changes:
	 * a closed form leaves them as they are. A recording that ends replaces the plan of its
	 * field, and so does a cleared one. */
	private readonly pendingReassignments = new Map<KeyRecorder, HotkeyOwner[]>();
	/** True while the conflict dialog is open on top: the form must not react to Escape, so
	 * the first one answers the dialog alone. */
	private resolvingConflict = false;

	private readonly _closed = new Event<void>();
	/** Raised when the form goes away, after a save or without one. */
	public get onClosed(): ExposedEvent<void> { return this._closed.expose(); }

	protected connectedCallback(): void {
		this.build();
		// Binds the texts, and translates them once right away.
		this.detachLanguage = bindLanguage(() => this.updateTexts());
		window.events.zoomFactorChanged.addHandler(this.handleZoomFactorChanged);
		window.events.settingsChanged.addHandler(this.handleSettingsChanged);
	}

	protected disconnectedCallback(): void {
		window.events.zoomFactorChanged.removeHandler(this.handleZoomFactorChanged);
		window.events.settingsChanged.removeHandler(this.handleSettingsChanged);
		document.removeEventListener("keyup", this.handleKeyUp);
		this.detachLanguage?.();
		this.detachLanguage = null;
	}

	/** The opening the form is on: how many times it was opened or closed so far. */
	public get generation(): number { return this.openGeneration; }

	/** The theme the open form holds in its dropdown: the pick of the draft, or the saved one
	 * while nothing was picked here. Null while the form is closed: then what is saved rules
	 * the window. The window applies this on an update from elsewhere (`index.ts`), so a
	 * telling that carries no theme of its own does not wipe the preview of the pick. */
	public get previewedTheme(): Theme | null {
		if (!this.isOpen) return null;
		return (this.themeElement.selectedItem?.value as Theme | undefined) ?? this.loadedSettings.theme;
	}

	/** Fills the device dropdowns with a listing that came in after the form was opened: what
	 * the user picked meanwhile is kept when the listing still has it. A listing of an opening
	 * that ended is ignored, and so is one for a form that is closed. */
	public updateDevices(devices: readonly AudioDeviceInfo[], expectedGeneration?: number): void {
		if (!this.isOpen || (expectedGeneration !== undefined && expectedGeneration !== this.openGeneration)) return;
		const mainVal = this.mainDeviceElement.selectedItem?.value;
		const secVal = this.secondaryDeviceElement.selectedItem?.value;
		loadDeviceDropdowns(this.mainDeviceElement, this.secondaryDeviceElement, devices);
		const foundMain = mainVal != null && this.mainDeviceElement.selectIfFound(item => item.value === mainVal);
		const foundSecondary = secVal != null && this.secondaryDeviceElement.selectIfFound(item => item.value === secVal);
		// Each dropdown falls back on its own: one device gone does not undo the pick of the other.
		if (!foundMain) {
			if (!this.mainDeviceElement.selectIfFound(item => item.value === this.loadedSettings.mainDevice)) {
				this.mainDeviceElement.selectIfFound(item => item.value === DEFAULT_DEVICE_ID);
			}
		}
		if (!foundSecondary) {
			if (!this.secondaryDeviceElement.selectIfFound(item => item.value === this.loadedSettings.secondaryDevice)) {
				this.secondaryDeviceElement.selectIfFound(item => item.value === NO_DEVICE_ID);
			}
		}
	}

	/** Shows the settings as they are saved. The form starts over as a draft of them. */
	public open(settings: ISettingsData, devices: readonly AudioDeviceInfo[], languages: readonly LanguageInfo[]): void {
		this.openGeneration++;
		this.isOpen = true;
		this.loadedSettings = settings;
		// The draft of the last opening is gone, its plans to reassign with it.
		this.pendingReassignments.clear();

		this.loadLanguages(languages, settings.locale);
		this.fillThemes(settings.theme);
		loadDeviceDropdowns(this.mainDeviceElement, this.secondaryDeviceElement, devices);
		selectDevices(this.mainDeviceElement, this.secondaryDeviceElement, settings);
		this.mainVolumeElement.value = settings.mainDeviceVolume;
		this.secondaryVolumeElement.value = settings.secondaryDeviceVolume;

		for (const name of actionNames) this.quickActionRecorders.get(name)!.keys = actionKeys(settings, name);
		this.pttRecorder.keys = settings.pttKeys;
		this.fillCloseActions(settings.closeAction);
		this.minimizeToTaskbarToggler.isOn = settings.minimizeToTaskbar;
		this.processKeysOnReleaseToggler.isOn = settings.processKeysOnRelease;
		this.soundsLocationElement.value = settings.soundsLocation;
		if (!settings.soundsLocation) void this.showDefaultLocation();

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

		// Language and theme. Both are saved like any other setting: the language changes the
		// interface over once the backend confirmed the save, the theme does while it is
		// picked, as the preview of the choice.
		const languageSection = this.createSection(body, "settings.appearance");
		this.addLabel(languageSection, "settings.language.label");
		this.languageElement = new Dropdown();
		languageSection.append(this.languageElement);
		this.addLabel(languageSection, "settings.theme");
		this.themeElement = new Dropdown();
		languageSection.append(this.themeElement);

		// Devices. A label is followed by its control: two labels in a row sit on one line.
		const deviceSection = this.createSection(body, "devices.title");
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
			// What the recording heard is the draft of the field: whether it may stay is said
			// now, not on the save.
			recorder.onRecorded.addHandler(({ keys, previousKeys }: KeysRecordedArgs) => {
				void this.resolveQuickActionRecorded(name, recorder, keys, previousKeys);
			});
			recorder.onClear.addHandler(() => { this.pendingReassignments.delete(recorder); });
			this.addLabel(hotkeySection, actionHotkeyMessageKeys[name]);
			hotkeySection.append(recorder);
		}
		this.pttRecorder = new KeyRecorder();
		this.addLabel(hotkeySection, "settings.ptt");
		hotkeySection.append(this.pttRecorder);

		// Behavior
		const behaviorSection = this.createSection(body, "settings.behavior");
		this.addLabel(behaviorSection, "settings.closeAction");
		this.closeActionElement = new Dropdown();
		behaviorSection.append(this.closeActionElement);
		this.minimizeToTaskbarToggler = this.createToggler("settings.minimizeToTaskbar");
		this.processKeysOnReleaseToggler = this.createToggler("settings.processKeysOnRelease");
		behaviorSection.append(this.minimizeToTaskbarToggler, this.processKeysOnReleaseToggler);

		// Files
		const fileSection = this.createSection(body, "settings.soundsLocation");
		this.soundsLocationElement = new FileSelector("", "folder");
		fileSection.append(this.soundsLocationElement);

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

		const footer = document.createElement("div");
		footer.classList.add("settings-footer");
		this.closeButton = Modal.getButton("", () => this.close());
		this.saveButton = Modal.getButton("", () => { void this.save(); });
		footer.append(this.closeButton, this.saveButton);

		this.append(header, body, footer);

		this.backButton.addEventListener("click", () => this.close());
		document.addEventListener("keyup", this.handleKeyUp);

		// The devices preview their volume while the slider moves, like the popup of the panel:
		// they are only saved with the rest, on Save.
		this.mainVolumeElement.onInput.addHandler(slider => window.actions.setDeviceVolumeLive("main", slider.value));
		this.secondaryVolumeElement.onInput.addHandler(slider => window.actions.setDeviceVolumeLive("secondary", slider.value));
		// The theme is previewed the moment it is picked, and saved with the rest: the window
		// goes back to what is saved when the form is left without a save (`close`).
		this.themeElement.onSelectedItem.addHandler(item =>
			applyTheme((item?.value as Theme | undefined) ?? this.loadedSettings.theme));
		// The zoom is the webview's own: it changes as the slider is let go.
		this.zoomElement.onValueChange.addHandler(slider => window.actions.zoomSet(slider.value));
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

	/** The three answers a close has, said in the language of the interface: rebuilt whenever
	 * it changes, with the choice of the draft kept. */
	private fillCloseActions(selected: CloseAction): void {
		this.closeActionElement.clearItems();
		this.closeActionElement.addItems(
			new DropdownItem(t("settings.closeAction.tray"), "tray"),
			new DropdownItem(t("settings.closeAction.minimize"), "minimize"),
			new DropdownItem(t("settings.closeAction.exit"), "exit"),
		);
		this.closeActionElement.selectItemWithValue(selected);
	}

	/** The two themes, said in the language of the interface: rebuilt whenever it changes,
	 * with the choice of the draft kept. */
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

	/** The location an empty setting stands for. */
	private async showDefaultLocation(): Promise<void> {
		const location = await window.actions.getDefaultMovePath();
		// The form may have been filled again, or filled in by the user, meanwhile.
		if (this.isOpen && this.soundsLocationElement.value === "") this.soundsLocationElement.value = location;
	}

	private async loadZoom(): Promise<void> {
		const factor = await window.actions.zoomGet();
		if (this.isOpen) this.zoomElement.value = factor;
	}

	private updateTexts(): void {
		this.titleElement.textContent = t("settings.title");
		this.backButton.lastElementChild!.textContent = t("settings.back");
		this.closeButton.textContent = t("common.close");
		this.saveButton.textContent = t(this.saving ? "settings.saving" : "common.save");
		for (const { element, key } of this.labels) element.textContent = t(key);
		// The answers a close has and the themes are said in the language shown now; the draft
		// keeps its pick.
		const closeAction = (this.closeActionElement.selectedItem?.value as CloseAction | undefined)
			?? this.loadedSettings?.closeAction ?? "tray";
		this.fillCloseActions(closeAction);
		const theme = (this.themeElement.selectedItem?.value as Theme | undefined)
			?? this.loadedSettings?.theme ?? "dark";
		this.fillThemes(theme);
		// The keys are built as nodes: the message only says where they go.
		this.zoomHintElement.replaceChildren(tDom("settings.zoom.hint", {
			ctrl: keyCap("Ctrl"), plus: keyCap("+"), minus: keyCap("−"), zero: keyCap("0"),
		}));
	}

	//#endregion

	//#region Saving

	/** Puts the form away without saving anything. The theme it previewed goes back to what
	 * is saved: a draft that is dropped is dropped whole. */
	public close(): void {
		if (!this.isOpen) return;
		this.openGeneration++;
		this.isOpen = false;
		this.stopRecording();
		applyTheme(this.loadedSettings.theme);
		this._closed.raise();
	}

	private stopRecording(): void {
		for (const recorder of [this.pttRecorder, ...this.quickActionRecorders.values()]) recorder.stop();
	}

	private quickActionKeys(): Partial<Record<ActionName, number[]>> {
		const keys: Partial<Record<ActionName, number[]>> = {};
		for (const [name, recorder] of this.quickActionRecorders) {
			// An action without a hotkey has no entry.
			if (recorder.keys.length > 0) keys[name] = [...recorder.keys];
		}
		return keys;
	}

	private async save(): Promise<void> {
		if (!this.isOpen || this.saving) return;
		// One save at a time, from the click on: a second one has nothing to wait for while the
		// location is still being read.
		this.saving = true;
		this.saveButton.textContent = t("settings.saving");
		this.saveButton.disabled = true;
		const location = await window.actions.parsePath(this.soundsLocationElement.value);
		// A bare file name is not a location.
		if (location === null) {
			this.saving = false;
			this.saveButton.disabled = false;
			this.saveButton.textContent = t("common.save");
			this.soundsLocationElement.warn();
			return;
		}

		// What a "Reassign" named among the quick actions is given up here and now: the fields
		// of the form give their bindings away before the settings are built from them. What it
		// named outside the settings waits for the save to go through.
		const externalReassignments: HotkeyOwner[] = [];
		for (const conflicts of this.pendingReassignments.values()) {
			for (const owner of conflicts) {
				if (owner.kind === "quickAction") this.quickActionRecorders.get(owner.action)!.keys = [];
				else externalReassignments.push(owner);
			}
		}

		const settings: OptionalSettings = {
			locale: (this.languageElement.selectedItem?.value as Locale | undefined) ?? this.loadedSettings.locale,
			theme: (this.themeElement.selectedItem?.value as Theme | undefined) ?? this.loadedSettings.theme,
			quickActionKeys: this.quickActionKeys(),
			soundsLocation: location,
			closeAction: (this.closeActionElement.selectedItem?.value as CloseAction | undefined)
				?? this.loadedSettings.closeAction,
			minimizeToTaskbar: this.minimizeToTaskbarToggler.isOn,
			pttKeys: [...this.pttRecorder.keys],
			processKeysOnRelease: this.processKeysOnReleaseToggler.isOn,
		};
		// The devices are saved with the rest, as the form shows them.
		const mainDevice = this.mainDeviceElement.selectedItem?.value;
		const secondaryDevice = this.secondaryDeviceElement.selectedItem?.value;
		if (typeof mainDevice === "string") settings.mainDevice = mainDevice;
		if (typeof secondaryDevice === "string") settings.secondaryDevice = secondaryDevice;
		settings.mainDeviceVolume = this.mainVolumeElement.value;
		settings.secondaryDeviceVolume = this.secondaryVolumeElement.value;

		try {
			await window.actions.saveSettings(settings);
		} catch (error) {
			// The draft stays as it is, and the error is said in the language still shown.
			const fallback = t("errors.settings.saveFailed");
			void new MessageModal(t("settings.title"), presentCommandError(error, fallback), true).open();
			return;
		} finally {
			this.saving = false;
			this.saveButton.disabled = false;
			this.saveButton.textContent = t("common.save");
		}

		// The settings are saved: the bindings a "Reassign" named outside them can go now. One
		// that fails is said, and the form closes all the same — its own change has gone
		// through.
		this.pendingReassignments.clear();
		if (externalReassignments.length > 0) {
			try {
				await applyReassignments(externalReassignments);
			} catch (error) {
				void new MessageModal(t("errors.library.saveFailed"), presentCommandError(error, t("errors.library.saveFailed")), true).open();
			}
		}
		this.isOpen = false;
		this.stopRecording();
		this._closed.raise();
	}

	//#endregion

	// Handlers

	/** A recording ended and the field of a quick action holds what it heard: what else holds
	 * the combination says whether it can stay. The quick actions are the draft of this form,
	 * so what the user edited here counts in as well. The plan made for the combination before
	 * is off either way: the field holds a new one now, or nothing. */
	private async resolveQuickActionRecorded(name: ActionName, recorder: KeyRecorder, keys: number[], previousKeys: number[]): Promise<void> {
		this.pendingReassignments.delete(recorder);
		if (!this.isOpen || keys.length === 0) return;
		const conflicts = await findHotkeyConflicts(keys, { kind: "quickAction", action: name }, this.quickActionKeys());
		if (conflicts.length === 0) return;

		// While the question is up, the form does not answer Escape: the first one goes to the
		// dialog alone, as an answer of "Cancel".
		this.resolvingConflict = true;
		try {
			const choice = await new HotkeyConflictModal(keys, conflicts).ask();
			if (choice === "reassign") this.pendingReassignments.set(recorder, conflicts);
			else if (choice === "cancel") recorder.keys = previousKeys;
		} finally {
			this.resolvingConflict = false;
		}
	}

	private handleKeyUp = (e: KeyboardEvent): void => {
		// Escape leaves the form, unless a hotkey is being recorded (Escape may be part of it)
		// or a conflict dialog is open on top of it.
		if (e.key === "Escape" && this.isOpen && !this.isRecording() && !this.resolvingConflict) this.close();
	};

	private isRecording(): boolean {
		return this.pttRecorder.isRecording || [...this.quickActionRecorders.values()].some(recorder => recorder.isRecording);
	}

	private handleZoomFactorChanged = (factor: number): void => {
		this.zoomElement.value = factor;
	};

	private handleSettingsChanged = (settings: ISettingsData): void => {
		// The language or the theme was changed from elsewhere (the tray menu, say) while the
		// form is open: the draft follows it, unless the user has already picked another here.
		if (!this.isOpen) return;
		const localeChanged = settings.locale !== this.loadedSettings.locale;
		const themeChanged = settings.theme !== this.loadedSettings.theme;
		if (!localeChanged && !themeChanged) return;
		if (localeChanged && this.languageElement.selectedItem?.value === this.loadedSettings.locale) {
			this.languageElement.selectItemWithValue(settings.locale);
		}
		if (themeChanged && this.themeElement.selectedItem?.value === this.loadedSettings.theme) {
			this.themeElement.selectItemWithValue(settings.theme);
		}
		this.loadedSettings = settings;
	};
}
