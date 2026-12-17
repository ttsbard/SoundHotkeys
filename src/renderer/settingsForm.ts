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
import type { AudioDeviceInfo, ISettingsData, OptionalSettings } from "../shared/models/dataInterfaces";
import { actionHotkeyMessageKeys, actionKeys, actionNames, type ActionName } from "../shared/quickActions";
import { Dropdown, FileSelector, KeyRecorder, Slider, Toggler } from "./elements";
import { DropDownItem as DropdownItem } from "./elements/dropdown";
import { MessageModal, Modal } from "./modals";
import { presentCommandError } from "../ipc/commandError";
import { DEFAULT_DEVICE_ID, NO_DEVICE_ID, loadDeviceDropdowns, selectDevices } from "./util/devices";
import Utils, { keyCap } from "./util/utils";

export default class SettingsForm extends HTMLElement {
	private languageElement!: Dropdown;
	private mainDeviceElement!: Dropdown;
	private secondaryDeviceElement!: Dropdown;
	private mainVolumeElement!: Slider;
	private secondaryVolumeElement!: Slider;
	private readonly quickActionRecorders = new Map<ActionName, KeyRecorder>();
	private pttRecorder!: KeyRecorder;
	private minToTrayToggler!: Toggler;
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

		this.loadLanguages(languages, settings.locale);
		loadDeviceDropdowns(this.mainDeviceElement, this.secondaryDeviceElement, devices);
		selectDevices(this.mainDeviceElement, this.secondaryDeviceElement, settings);
		this.mainVolumeElement.value = settings.mainDeviceVolume;
		this.secondaryVolumeElement.value = settings.secondaryDeviceVolume;

		for (const name of actionNames) this.quickActionRecorders.get(name)!.keys = actionKeys(settings, name);
		this.pttRecorder.keys = settings.pttKeys;
		this.minToTrayToggler.isOn = settings.minToTray;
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

		// Language
		const languageSection = this.createSection(body, "settings.language");
		this.languageElement = new Dropdown();
		languageSection.append(this.languageElement);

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
			this.addLabel(hotkeySection, actionHotkeyMessageKeys[name]);
			hotkeySection.append(recorder);
		}
		this.pttRecorder = new KeyRecorder();
		this.addLabel(hotkeySection, "settings.ptt");
		hotkeySection.append(this.pttRecorder);

		// Behavior
		const behaviorSection = this.createSection(body, "settings.behavior");
		this.minToTrayToggler = this.createToggler("settings.minToTray");
		this.processKeysOnReleaseToggler = this.createToggler("settings.processKeysOnRelease");
		behaviorSection.append(this.minToTrayToggler, this.processKeysOnReleaseToggler);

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
		// The keys are built as nodes: the message only says where they go.
		this.zoomHintElement.replaceChildren(tDom("settings.zoom.hint", {
			ctrl: keyCap("Ctrl"), plus: keyCap("+"), minus: keyCap("−"), zero: keyCap("0"),
		}));
	}

	//#endregion

	//#region Saving

	/** Puts the form away without saving anything. */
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

		const settings: OptionalSettings = {
			locale: (this.languageElement.selectedItem?.value as Locale | undefined) ?? this.loadedSettings.locale,
			quickActionKeys: this.quickActionKeys(),
			soundsLocation: location,
			minToTray: this.minToTrayToggler.isOn,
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
		this.isOpen = false;
		this.stopRecording();
		this._closed.raise();
	}

	//#endregion

	// Handlers

	private handleKeyUp = (e: KeyboardEvent): void => {
		// Escape leaves the form, unless a hotkey is being recorded (Escape may be part of it).
		if (e.key === "Escape" && this.isOpen && !this.isRecording()) this.close();
	};

	private isRecording(): boolean {
		return this.pttRecorder.isRecording || [...this.quickActionRecorders.values()].some(recorder => recorder.isRecording);
	}

	private handleZoomFactorChanged = (factor: number): void => {
		this.zoomElement.value = factor;
	};

	private handleSettingsChanged = (settings: ISettingsData): void => {
		// The language was changed from elsewhere (the tray menu) while the form is open: the
		// draft follows it, unless the user has already picked another language here.
		if (!this.isOpen || settings.locale === this.loadedSettings.locale) return;
		if (this.languageElement.selectedItem?.value === this.loadedSettings.locale) {
			this.languageElement.selectItemWithValue(settings.locale);
		}
		this.loadedSettings = settings;
	};
}
