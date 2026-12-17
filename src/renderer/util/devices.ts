/**
 * The two device dropdowns, filled and selected the same way wherever they are shown: in the
 * devices popup of the panel and in the settings.
 */

import { t } from "../../i18n";
import type { AudioDeviceInfo, ISettingsData } from "../../shared/models/dataInterfaces";
import type Dropdown from "../elements/dropdown";
import { DropDownItem } from "../elements/dropdown";

/** Whatever device the system plays on (`DEFAULT_DEVICE_ID` of `ms-audio`). */
export const DEFAULT_DEVICE_ID = "default";

/** The id of "no secondary device": every sound then plays on the main one only. */
export const NO_DEVICE_ID = "";

type DeviceSettings = Pick<ISettingsData, "mainDevice" | "secondaryDevice">;

/**
 * Empties the dropdowns and fills them. The main device starts with the system default; the
 * secondary one starts with "None". Device names are the system's and are not translated.
 */
export function loadDeviceDropdowns(main: Dropdown, secondary: Dropdown, devices: readonly AudioDeviceInfo[]): void {
	main.clearItems();
	secondary.clearItems();
	secondary.addItem(new DropDownItem(t("devices.none"), NO_DEVICE_ID));
	main.addItem(new DropDownItem(t("devices.default"), DEFAULT_DEVICE_ID));
	secondary.addItem(new DropDownItem(t("devices.default"), DEFAULT_DEVICE_ID));
	for (const device of devices) {
		main.addItem(new DropDownItem(device.name, device.id));
		secondary.addItem(new DropDownItem(device.name, device.id));
	}
}

/** Selects what the settings say, without asking for anything: a main device that is gone
 * gives the system default, a secondary one that is gone gives none. */
export function selectDevices(main: Dropdown, secondary: Dropdown, settings: DeviceSettings): void {
	const foundMain = main.selectIfFound(item => item.value === settings.mainDevice);
	if (!foundMain) main.selectIfFound(item => item.value === DEFAULT_DEVICE_ID);

	const foundSecondary = secondary.selectIfFound(item => item.value === settings.secondaryDevice);
	if (!foundSecondary) secondary.selectIfFound(item => item.value === NO_DEVICE_ID);
}
