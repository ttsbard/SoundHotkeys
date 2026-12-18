/**
 * The audio outputs of the settings (`docs/roadmaps/06-settings-gemini.md`, task 3). Both lists
 * save the id of what is picked, as it is picked. A device that is unplugged is not given up: the
 * system default, or none, stands in for it on the list alone, and the device is selected again
 * by a listing that has it — unless the user chose another meanwhile. A listing that comes late,
 * or that fails, is dealt with where it belongs.
 */

import { readFileSync } from "node:fs";
import { afterAll, beforeAll, describe, expect, test, vi } from "vitest";
import type { AudioDeviceInfo } from "../src/shared/models/dataInterfaces";
import {
	all, choose, click, dragSlider, holdDevices, holdSaves, mountApp, nth, one, settingsButton, settle, textOf,
	type MockTransport,
} from "./helpers/app";

/** A device known by an id that is not its name, as the ids of WASAPI are. */
const cable = "{0.0.0.00000000}.{a1b2c3d4-5e6f}";
const speakers: AudioDeviceInfo = { id: "Speakers", name: "Speakers", isDefault: true };
/** The same name as the first one: the two are told apart by their id alone. */
const twin: AudioDeviceInfo = { id: "Speakers #2", name: "Speakers", isDefault: false };
const headphones: AudioDeviceInfo = { id: "Headphones", name: "Headphones", isDefault: false };
const virtualCable: AudioDeviceInfo = { id: cable, name: "CABLE Input", isDefault: false };
const everyDevice = [speakers, twin, headphones, virtualCable];
const noDevices: AudioDeviceInfo[] = [];
/** What the backend refuses the listing with. */
const refusal = { code: "ipc.unknown", message: "The audio service is not answering.", retryable: true };

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp({
		devices: everyDevice,
		settings: { mainDevice: twin.id, secondaryDevice: virtualCable.id, mainDeviceVolume: 0.8, secondaryDeviceVolume: 0.4 },
	});
});

afterAll(async () => {
	await app.stop();
});

const form = "ms-settings";
const main = (): Element => nth(`${form} ms-dropdown`, 2);
const secondary = (): Element => nth(`${form} ms-dropdown`, 3);
const isOpen = (): boolean => one("#panel-right").classList.contains("settings-open");
const selected = (dropdown: Element): string => dropdown.querySelector(".dropdown-text")?.textContent ?? "";
const options = (dropdown: Element): Array<string | undefined> => all("ms-dropdownitem", dropdown).map(item => item.textContent);
/** Where in its list a dropdown selected: an option of one name is told from another's by it. */
const selectedIndex = (dropdown: Element): number => all("ms-dropdownitem", dropdown).findIndex(item => item.classList.contains("selected"));
const notice = (): HTMLElement => one<HTMLElement>(`${form} .settings-notice`);
const retry = (): HTMLButtonElement => one<HTMLButtonElement>(`${form} .settings-notice button`);
const openSettings = async (): Promise<void> => {
	click(one(settingsButton));
	await settle();
};
const back = async (): Promise<void> => {
	click(one(`${form} .settings-back`));
	await settle();
};
/** Every patch the form saved, in order. */
const patches = (): Array<Record<string, unknown>> => app.callsTo("saveSettings").map(call => call[0] as Record<string, unknown>);
/** The devices the last launch was sent to play on. */
const lastRoute = (): ReadonlyArray<{ id: string, volume: number }> => app.sentEvents("play").at(-1)!.data.devices;

describe("the output devices of the settings", () => {
	test("show each device by its id, and save what is picked by its id: none for a secondary output that is off", async () => {
		await openSettings();
		// Two devices called "Speakers": the second is the one saved, and it is the one selected.
		expect(options(main())).toEqual(["Default", "Speakers", "Speakers", "Headphones", "CABLE Input"]);
		expect(selectedIndex(main())).toBe(2);
		expect(selected(main())).toBe("Speakers");
		expect(options(secondary())).toEqual(["None", "Default", "Speakers", "Speakers", "Headphones", "CABLE Input"]);
		expect(selectedIndex(secondary())).toBe(5);
		expect(selected(secondary())).toBe("CABLE Input");
		// Showing them wrote nothing.
		expect(app.callsTo("saveSettings")).toHaveLength(0);

		app.clearHistory();
		choose(main(), "Headphones");
		choose(secondary(), "None");
		await settle();
		// The patch carries the field alone, by its id — not through the commands of the popup of
		// the panel, and not the rest of the form.
		expect(patches()).toEqual([{ mainDevice: "Headphones" }, { secondaryDevice: "" }]);
		expect(app.callsTo("setMainDevice")).toHaveLength(0);
		expect(app.callsTo("setSecondaryDevice")).toHaveLength(0);

		// The cable is saved under the id the system knows it by, which is not its name; the first
		// of the two "Speakers" under its own id.
		app.clearHistory();
		choose(secondary(), "CABLE Input");
		await settle();
		expect(patches()).toEqual([{ secondaryDevice: cable }]);
		app.clearHistory();
		click(nth("ms-dropdownitem", 1, main()));
		await settle();
		expect(patches()).toEqual([{ mainDevice: "Speakers" }]);
		app.clearHistory();
		choose(main(), "Default");
		await settle();
		expect(patches()).toEqual([{ mainDevice: "default" }]);
		expect(app.savedSettings()).toMatchObject({ mainDevice: "default", secondaryDevice: cable });

		// Opened again, the lists show what is saved.
		await back();
		app.clearHistory();
		await openSettings();
		expect(selectedIndex(main())).toBe(0);
		expect(selectedIndex(secondary())).toBe(5);
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		await back();
	});

	test("save the volume of each output on its own, and hear it on that output alone while the slider moves", async () => {
		await openSettings();
		app.clearHistory();
		dragSlider(nth(`${form} ms-slider`, 0), 0.5);
		await settle();
		expect(app.callsTo("setDeviceVolumeLive")).toEqual([["main", 0.5]]);
		expect(patches()).toEqual([{ mainDeviceVolume: 0.5 }]);
		expect(app.savedSettings().secondaryDeviceVolume).toBe(0.4);

		app.clearHistory();
		dragSlider(nth(`${form} ms-slider`, 1), 0.25);
		await settle();
		expect(app.callsTo("setDeviceVolumeLive")).toEqual([["secondary", 0.25]]);
		expect(patches()).toEqual([{ secondaryDeviceVolume: 0.25 }]);
		expect(app.savedSettings().mainDeviceVolume).toBe(0.5);

		// A device picked carries no volume with it.
		app.clearHistory();
		choose(main(), "Headphones");
		await settle();
		expect(patches()).toEqual([{ mainDevice: "Headphones" }]);
		expect(app.savedSettings()).toMatchObject({ mainDeviceVolume: 0.5, secondaryDeviceVolume: 0.25 });
		await back();
	});

	test("keep a device that is unplugged: another stands in on the list alone, the profile keeps its id, and it is back when a listing has it", async () => {
		// What is saved names the headphones and the cable; both are unplugged.
		window.actions.saveSettings({ mainDevice: headphones.id, secondaryDevice: virtualCable.id });
		await settle();
		app.setDevices([speakers, twin]);
		app.clearHistory();
		await openSettings();
		expect(options(main())).toEqual(["Default", "Speakers", "Speakers"]);
		// The system default stands in for the main device, none for the secondary one.
		expect(selected(main())).toBe("Default");
		expect(selected(secondary())).toBe("None");

		// Nothing of that is the user's: the profile keeps the devices that are gone, and no fill
		// of the lists writes.
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		expect(app.savedSettings()).toMatchObject({ mainDevice: headphones.id, secondaryDevice: virtualCable.id });

		// Another field changed meanwhile writes that field alone: what stands in on the lists
		// does not make its way into the profile, and the telling of the save leaves the stand-ins.
		app.clearHistory();
		dragSlider(nth(`${form} ms-slider`, 0), 0.3);
		await settle();
		expect(patches()).toEqual([{ mainDeviceVolume: 0.3 }]);
		expect(selected(main())).toBe("Default");
		expect(selected(secondary())).toBe("None");
		expect(app.savedSettings()).toMatchObject({ mainDevice: headphones.id, secondaryDevice: virtualCable.id });

		// The devices are plugged in again: selected again by the next opening, with nothing
		// written for it — and what a window made again starts from.
		app.setDevices(everyDevice);
		app.clearHistory();
		await back();
		await openSettings();
		expect(selected(main())).toBe("Headphones");
		expect(selected(secondary())).toBe("CABLE Input");
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		expect((await app.getInitialContent()).settings).toMatchObject({ mainDevice: headphones.id, secondaryDevice: virtualCable.id });
		await back();
	});

	test("take the device that stands in for the one saved once the user picks it: the pick is saved, and the device that comes back does not replace it", async () => {
		app.setDevices([speakers]);
		await openSettings();
		expect(selected(main())).toBe("Default");
		expect(selected(secondary())).toBe("None");

		app.clearHistory();
		// Picked by hand, the stand-in is a choice like any other: "default" is what is saved.
		choose(main(), "Default");
		await settle();
		expect(patches()).toEqual([{ mainDevice: "default" }]);
		// The secondary output switched off by hand: saved as no device.
		choose(secondary(), "None");
		await settle();
		expect(patches()).toEqual([{ mainDevice: "default" }, { secondaryDevice: "" }]);
		expect(app.savedSettings()).toMatchObject({ mainDevice: "default", secondaryDevice: "" });

		// The devices are back, and kept out: the user chose, and the choice is what the lists show.
		app.setDevices(everyDevice);
		await back();
		app.clearHistory();
		await openSettings();
		expect(selected(main())).toBe("Default");
		expect(selected(secondary())).toBe("None");
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		await back();
	});

	test("list the device that is saved as soon as a listing has it, from a cache that had nothing", async () => {
		// Saved with both devices; listed without them, so that the window has nothing to show
		// but the stand-ins.
		window.actions.saveSettings({ mainDevice: headphones.id, secondaryDevice: virtualCable.id });
		await settle();
		app.setDevices(noDevices);
		app.clearHistory();
		await openSettings();
		await settle();
		// Nothing to pick from but the stand-ins — and the system default, which every machine has.
		expect(options(main())).toEqual(["Default"]);
		expect(options(secondary())).toEqual(["None", "Default"]);
		expect(selected(main())).toBe("Default");
		expect(selected(secondary())).toBe("None");
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		await back();

		// The devices are plugged in again. The form opens on the cache, which has nothing...
		app.setDevices(everyDevice);
		const holders = holdDevices();
		app.clearHistory();
		await openSettings();
		expect(holders).toHaveLength(1);
		expect(options(main())).toEqual(["Default"]);
		expect(selected(main())).toBe("Default");
		expect(selected(secondary())).toBe("None");
		// ...and the listing that comes restores the devices that are saved, with nothing written.
		holders[0]!();
		await settle();
		expect(selected(main())).toBe("Headphones");
		expect(selected(secondary())).toBe("CABLE Input");
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		expect(app.savedSettings()).toMatchObject({ mainDevice: headphones.id, secondaryDevice: virtualCable.id });
		await back();
	});

	test("keep what the user picked before the listing answered, over what was saved and over what stands in", async () => {
		// The same start: nothing in the cache, the stand-ins on the lists.
		app.setDevices(noDevices);
		await openSettings();
		await settle();
		await back();
		app.setDevices(everyDevice);
		const holders = holdDevices();
		app.clearHistory();
		await openSettings();
		expect(holders).toHaveLength(1);
		expect(options(secondary())).toEqual(["None", "Default"]);

		// Until the listing comes, only the stand-ins are there to be picked: the user picks
		// "Default" for the secondary output.
		choose(secondary(), "Default");
		await settle();
		expect(patches()).toEqual([{ secondaryDevice: "default" }]);
		holders[0]!();
		await settle();
		// The pick stays over what was saved; the main device, which the user did not touch, is
		// back from the listing.
		expect(selected(secondary())).toBe("Default");
		expect(selected(main())).toBe("Headphones");
		expect(patches()).toEqual([{ secondaryDevice: "default" }]);
		expect(app.savedSettings()).toMatchObject({ mainDevice: headphones.id, secondaryDevice: "default" });
		vi.restoreAllMocks();
		await back();

		// Picked while its write is on its way: the pick is what the lists show, opened again,
		// until it is saved.
		const savers = holdSaves();
		app.clearHistory();
		await openSettings();
		choose(secondary(), "CABLE Input");
		await settle();
		expect(savers).toHaveLength(1);
		expect(app.savedSettings().secondaryDevice).toBe("default");
		await back();
		await openSettings();
		expect(selected(secondary())).toBe("CABLE Input");
		savers[0]!();
		await settle();
		expect(app.savedSettings().secondaryDevice).toBe(cable);
		expect(selected(secondary())).toBe("CABLE Input");
		await back();
	});

	test("drop the answer of an opening that ended: a late listing does not replace what a newer one listed", async () => {
		const holders = holdDevices();
		app.clearHistory();
		await openSettings();
		expect(holders).toHaveLength(1);
		await back();
		await openSettings();
		expect(holders).toHaveLength(2);
		// The newer ask is answered first, with the devices as they are now.
		holders[1]!();
		await settle();
		expect(options(main())).toEqual(["Default", "Speakers", "Speakers", "Headphones", "CABLE Input"]);
		expect(selected(main())).toBe("Headphones");

		// The older one after it, with a listing from before the headphones and the cable were
		// plugged in: it is dropped, and the lists stay as the newer one filled them.
		app.setDevices([speakers, twin]);
		holders[0]!();
		await settle();
		expect(options(main())).toEqual(["Default", "Speakers", "Speakers", "Headphones", "CABLE Input"]);
		expect(selected(main())).toBe("Headphones");

		// What the next opening starts from is the newer listing, not the late one.
		app.setDevices(everyDevice);
		await back();
		await openSettings();
		expect(holders).toHaveLength(3);
		expect(options(main())).toEqual(["Default", "Speakers", "Speakers", "Headphones", "CABLE Input"]);
		expect(selected(main())).toBe("Headphones");
		holders[2]!();
		await settle();
		expect(selected(secondary())).toBe("CABLE Input");
		await back();
	});

	test("say when the devices could not be listed, keep what the lists have, and ask again", async () => {
		await openSettings();
		await back();
		app.failNext("getAudioDevices", refusal);
		app.clearHistory();
		await openSettings();
		// Said in the section of the devices, in the language of the interface and without the
		// text of the backend.
		expect(notice().hidden).toBe(false);
		expect(textOf("span", notice())).toBe("The audio devices could not be listed.");
		expect(textOf("button", notice())).toBe("Try again");
		// The lists keep the devices the window listed before, with what is saved selected in them.
		expect(selected(main())).toBe("Headphones");
		expect(selected(secondary())).toBe("CABLE Input");
		expect(app.callsTo("saveSettings")).toHaveLength(0);

		// Asked again, and it fails once more: the notice goes at the click and comes back.
		app.failNext("getAudioDevices", refusal);
		app.clearHistory();
		click(retry());
		expect(notice().hidden).toBe(true);
		await settle();
		expect(app.callsTo("getAudioDevices")).toHaveLength(1);
		expect(notice().hidden).toBe(false);
		expect(textOf("span", notice())).toBe("The audio devices could not be listed.");

		// Asked again, and the devices answer: the notice goes, and the lists are as the devices
		// are now. The cable is gone: none stands in for it on the list, and the profile keeps it.
		app.setDevices([speakers, headphones]);
		app.clearHistory();
		click(retry());
		await settle();
		expect(app.callsTo("getAudioDevices")).toHaveLength(1);
		expect(notice().hidden).toBe(true);
		expect(options(main())).toEqual(["Default", "Speakers", "Headphones"]);
		expect(selected(main())).toBe("Headphones");
		expect(selected(secondary())).toBe("None");
		expect(app.savedSettings().secondaryDevice).toBe(cable);
		await back();
	});

	test("list again from the notice after a start with nothing listed", async () => {
		// The window started while the devices could not be listed, with the headphones saved.
		window.actions.saveSettings({ mainDevice: headphones.id, secondaryDevice: virtualCable.id });
		await settle();
		app.setDevices(noDevices);
		app.clearHistory();
		await openSettings();
		await settle();
		await back();
		app.setDevices(everyDevice);
		app.failNext("getAudioDevices", refusal);
		app.clearHistory();
		await openSettings();
		expect(options(main())).toEqual(["Default"]);
		expect(selected(main())).toBe("Default");
		expect(notice().hidden).toBe(false);
		expect(app.callsTo("saveSettings")).toHaveLength(0);

		// Asked again with the devices back: the lists are filled, and what is saved is selected.
		click(retry());
		await settle();
		expect(notice().hidden).toBe(true);
		expect(selected(main())).toBe("Headphones");
		expect(selected(secondary())).toBe("CABLE Input");
		expect(app.callsTo("saveSettings")).toHaveLength(0);
		await back();
	});

	test("have the next sound launched play on the devices as saved, from the settings page itself", async () => {
		app.setDevices(everyDevice);
		await openSettings();
		app.clearHistory();
		choose(main(), "Speakers");
		choose(secondary(), "CABLE Input");
		dragSlider(nth(`${form} ms-slider`, 0), 0.6);
		dragSlider(nth(`${form} ms-slider`, 1), 0.3);
		await settle();
		// A hotkey, while the settings are open: the launch goes out with the devices as saved,
		// each with the volume of its own.
		window.actions.play("s-applause");
		expect(lastRoute()).toEqual([{ id: "Speakers", volume: 0.6 }, { id: cable, volume: 0.3 }]);

		// The secondary output switched off: the next launch goes to the main device alone.
		choose(secondary(), "None");
		await settle();
		window.actions.play("s-laugh");
		expect(lastRoute()).toEqual([{ id: "Speakers", volume: 0.6 }]);

		// A window made again — from the tray, or after a start — starts from what is saved.
		expect((await app.getInitialContent()).settings).toMatchObject({
			mainDevice: "Speakers", secondaryDevice: "", mainDeviceVolume: 0.6, secondaryDeviceVolume: 0.3,
		});
		window.actions.stopAll();
		await back();
	});

	test("say a listing that fails in the language of the interface, and never for an opening that ended", async () => {
		await openSettings();
		window.actions.saveSettings({ mainDevice: headphones.id, secondaryDevice: virtualCable.id });
		await settle();
		app.clearHistory();
		choose(nth(`${form} ms-dropdown`, 0), "Русский");
		await settle();
		// Said again in that language on the spot, with the choice kept and nothing written:
		// "Default" and "None" are messages, the device names the system's.
		expect(options(main())).toEqual(["По умолчанию", "Speakers", "Speakers", "Headphones", "CABLE Input"]);
		expect(options(secondary())).toEqual(["Нет", "По умолчанию", "Speakers", "Speakers", "Headphones", "CABLE Input"]);
		expect(selected(main())).toBe("Headphones");
		expect(selected(secondary())).toBe("CABLE Input");
		expect(patches()).toEqual([{ locale: "ru" }]);
		app.setDevices(everyDevice);
		app.failNext("getAudioDevices", refusal);
		app.clearHistory();
		await openSettings();
		expect(notice().hidden).toBe(false);
		expect(textOf("span", notice())).toBe("Не удалось получить список устройств вывода.");
		expect(textOf("button", notice())).toBe("Повторить");

		// Opened again with the listing working: nothing is said.
		await back();
		await openSettings();
		expect(notice().hidden).toBe(true);

		// An opening that ended is not told of its listing: left and opened again while its ask
		// was on its way, the failure of that ask is dropped, and the form that is shown keeps
		// quiet.
		let failLate = (): void => undefined;
		vi.spyOn(window.actions, "getAudioDevices").mockImplementationOnce(() => new Promise((_resolve, reject) => {
			failLate = () => reject(refusal);
		}));
		app.clearHistory();
		await openSettings();
		await back();
		await openSettings();
		expect(app.callsTo("getAudioDevices")).toHaveLength(1);
		failLate();
		await settle();
		expect(notice().hidden).toBe(true);
		expect(isOpen()).toBe(true);
		await back();
	});

	test("hide the notice by its attribute alone, the rule of its layout notwithstanding", () => {
		const css = readFileSync("src/res/css/Settings.css", "utf8");
		const hidden = css.indexOf("ms-settings .settings-notice[hidden]");
		expect(hidden).toBeGreaterThanOrEqual(0);
		expect(css.slice(css.indexOf("{", hidden), css.indexOf("}", hidden))).toContain("display: none");
	});
});
