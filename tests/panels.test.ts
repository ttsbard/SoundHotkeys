/**
 * The window on a mock backend: the soundboards are listed, the current one shows its sounds
 * and its groups the way `003-group-ui.md` lays them out, and the command that opens the
 * settings sits under the list of groups.
 */

import { afterAll, beforeAll, describe, expect, test } from "vitest";
import type { ISoundData } from "../src/shared/models/dataInterfaces";
import {
	all, byText, click, groupRows, mountApp, nth, one, raise, settingsButton, settle, textOf, typeInto,
	type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp();
});

afterAll(async () => {
	await app.stop();
});

const soundsTitle = "ms-soundlist .sounds-section .section-title";
const groupsTitle = "ms-soundlist .groups-section .section-title";
const soundItems = "ms-soundlist ms-sound";
const soundNames = (): Array<string | undefined> =>
	all(soundItems).map(item => item.querySelector(".root span")?.textContent);
const rowOf = (name: string): HTMLElement => all<HTMLElement>(groupRows)
	.find(row => row.querySelector(".group-name")?.textContent === name)!;
const progressOf = (name: string): string => rowOf(name).querySelector(".group-progress")?.textContent ?? "";
const boardItem = (name: string): HTMLElement => byText<HTMLElement>("ms-soundboardlist ms-soundboard .title", name)
	.closest("ms-soundboard") as HTMLElement;

describe("the panels", () => {
	test("list the soundboards, the current one selected", () => {
		const items = all<HTMLElement>("ms-soundboardlist ms-soundboard");
		expect(items.map(item => item.querySelector(".title")?.textContent)).toEqual(["Default", "Field", "Empty"]);
		expect(items.map(item => item.classList.contains("selected"))).toEqual([true, false, false]);
		// The icon of a soundboard with a folder behind it, with a tooltip that says so.
		expect(items[1]!.querySelector(".icon")?.textContent).toBe("link");
		items[1]!.querySelector(".icon")!.dispatchEvent(new MouseEvent("mouseenter"));
		expect(textOf("#tooltip-layer ms-tooltip")).toBe("Linked folder");
		expect(items[0]!.querySelector(".icon")?.textContent).toBe("graphic_eq");
	});

	test("show the sounds of the current soundboard in the grid, and only them", () => {
		expect(soundNames()).toEqual(["Applause", "Laugh", "Drum roll", "Fanfare"]);
		expect(textOf(soundsTitle)).toBe("Sounds (4)");
		// The hotkey of a sound is written under its name; a sound without one says so.
		const applause = nth(soundItems, 0);
		expect(nth(".root span", 1, applause).textContent).toBe("F1");
		expect(nth(".root span", 1, nth(soundItems, 1)).textContent).toBe("Not assigned");
	});

	test("show the groups under the sounds, each with its mode and its counter", () => {
		expect(textOf(groupsTitle)).toBe("Groups (3)");
		expect(all(groupRows).map(row => row.querySelector(".group-name")?.textContent))
			.toEqual(["Reactions", "Tracks", "Greetings"]);
		// Shuffle and Sequence show how far they got; the other modes only how many they hold.
		expect(all(groupRows).map(row => row.querySelector(".group-mode-badge")?.textContent))
			.toEqual(["[Shuffle]", "[Sequence]", "[Random]"]);
		expect(progressOf("Reactions")).toBe("2/4");
		expect(progressOf("Tracks")).toBe("0/3");
		expect(progressOf("Greetings")).toBe("2");
		// The groups are not in the grid of the sounds.
		expect(soundNames()).toHaveLength(4);
		// Nothing plays: no row says so.
		expect(all(`${groupRows} .group-header.playing`)).toHaveLength(0);
	});

	test("keep the settings and quit buttons at the bottom of the left sidebar, and the settings closed", () => {
		const button = one<HTMLElement>(settingsButton);
		expect(button.querySelector("span")?.textContent).toBe("Settings");
		expect(button.title).toBe("Settings");
		expect(button.closest("#panel-left #sidebar-footer")).not.toBeNull();
		const quit = one<HTMLElement>("#button-quitApp");
		expect(quit.querySelector("span")?.textContent).toBe("Quit");
		expect(quit.closest("#panel-left #sidebar-footer")).not.toBeNull();
		expect(one("#panel-right").classList.contains("settings-open")).toBe(false);
	});
});

describe("the groups", () => {
	test("open on their arrow, with the sounds gone through in a Shuffle cycle marked", async () => {
		const reactions = rowOf("Reactions");
		expect(reactions.querySelector(".group-body")?.hasAttribute("hidden")).toBe(true);
		click(reactions.querySelector("button.toggle"));
		await settle();

		const body = reactions.querySelector(".group-body")!;
		expect(body.hasAttribute("hidden")).toBe(false);
		const rows = all<HTMLElement>(":scope > .child-row", body);
		expect(rows.map(row => row.querySelector(".child-name")?.textContent))
			.toEqual(["reaction_01", "reaction_02", "reaction_03", "reaction_04"]);
		expect(rows.filter(row => row.classList.contains("played")).map(row => row.dataset.uuid)).toEqual(["r1", "r3"]);
		// Every row starts its sound; the ones of a group can also be taken out of it.
		expect(rows.every(row => row.querySelector("button.child-play") !== null)).toBe(true);
		expect(rows.every(row => row.querySelector("button.child-remove") !== null)).toBe(true);
		// Collapsing keeps what was loaded: opening again shows it right away.
		click(reactions.querySelector("button.toggle"));
		expect(reactions.querySelector(".group-body")?.hasAttribute("hidden")).toBe(true);
		click(reactions.querySelector("button.toggle"));
		expect(all(":scope > .child-row", reactions.querySelector(".group-body")!)).toHaveLength(4);
	});

	test("say so while they play, and stop saying it, without being asked", async () => {
		const reactions = rowOf("Reactions");
		// The backend reports what plays, here directly as the event does.
		raise("playing", ["board-default", "g-reactions", "r2"]);
		expect(reactions.querySelector(".group-header")?.classList.contains("playing")).toBe(true);
		const row = all<HTMLElement>(":scope > .child-row", reactions.querySelector(".group-body")!)
			.find(child => child.dataset.uuid === "r2")!;
		expect(row.classList.contains("playing")).toBe(true);
		expect(row.querySelector("button.child-play i")?.textContent).toBe("stop");
		expect(row.querySelector("button.child-play")?.getAttribute("aria-label")).toBe("Stop");

		raise("notPlaying", ["board-default", "g-reactions", "r2"]);
		expect(reactions.querySelector(".group-header")?.classList.contains("playing")).toBe(false);
		expect(row.classList.contains("playing")).toBe(false);
		expect(row.querySelector("button.child-play i")?.textContent).toBe("play_arrow");
		expect(row.querySelector("button.child-play")?.getAttribute("aria-label")).toBe("Play");
	});

	test("ask for their sound by its uuid, without touching the group's turn", () => {
		app.clearHistory();
		const reactions = rowOf("Reactions");
		click(all<HTMLElement>(":scope > .child-row", reactions.querySelector(".group-body")!).find(child => child.dataset.uuid === "r2")
			?.querySelector("button.child-play"));
		expect(app.callsTo("play")).toEqual([["r2"]]);
		expect(app.sentEvents("groupProgressChanged")).toHaveLength(0);
		expect(progressOf("Reactions")).toBe("2/4");
	});

	test("are found by what they contain, even when they were never opened", async () => {
		typeInto(one<HTMLInputElement>("#soundlist-searchbox"), "track_0");
		await settle();
		// The name index of the soundboard knows the children of every group.
		expect(all<HTMLElement>(groupRows).map(row => row.style.display)).toEqual(["none", "", "none"]);
		expect(soundNames().length).toBe(4);
		expect(all<HTMLElement>(soundItems).every(item => item.style.display === "none")).toBe(true);

		// A sound is found by its own name; the groups that hold nothing of the kind are hidden.
		typeInto(one<HTMLInputElement>("#soundlist-searchbox"), "Laugh");
		await settle();
		expect(all<HTMLElement>(soundItems).map(item => item.style.display)).toEqual(["none", "", "none", "none"]);
		expect(all<HTMLElement>(groupRows).every(row => row.style.display === "none")).toBe(true);

		// Closing the search shows everything again.
		typeInto(one<HTMLInputElement>("#soundlist-searchbox"), "");
		await settle();
		expect(all<HTMLElement>(soundItems).every(item => item.style.display === "")).toBe(true);
		expect(all<HTMLElement>(groupRows).every(row => row.style.display === "")).toBe(true);
	});

	test("follow what the backend does to them", async () => {
		// A group created elsewhere (a hotkey, the tray): it arrives expanded.
		const created = await window.actions.createEmptyGroup("board-default", "Jingles", "first");
		await settle();
		expect(all(groupRows).map(row => row.querySelector(".group-name")?.textContent))
			.toEqual(["Reactions", "Tracks", "Greetings", "Jingles"]);
		expect(textOf(groupsTitle)).toBe("Groups (4)");
		const jingles = rowOf("Jingles");
		expect(jingles.querySelector(".group-body")?.hasAttribute("hidden")).toBe(false);
		expect(textOf(".group-empty", jingles)).toBe("Drag files here or press + to add them.");
		expect(progressOf("Jingles")).toBe("0");

		// Sounds added to the soundboard take their place in the grid.
		const chime: ISoundData = { uuid: "s-chime", name: "Chime", volume: 1, keys: [], path: "C:\\Sounds\\Chime.mp3", isGroup: false };
		await window.actions.addSounds([chime], "board-default", false, 0);
		await settle();
		expect(soundNames()).toEqual(["Chime", "Applause", "Laugh", "Drum roll", "Fanfare"]);
		expect(textOf(soundsTitle)).toBe("Sounds (5)");
		expect(all(groupRows)).toHaveLength(4);

		// Renamed: the row says the new name.
		window.actions.editPlayable({ ...created, name: "Jingles and stings" });
		expect(rowOf("Jingles and stings")).toBeDefined();
		expect(textOf(groupsTitle)).toBe("Groups (4)");

		// Removed: the row is gone, the counter follows.
		window.actions.deletePlayable(created.uuid);
		expect(all(groupRows)).toHaveLength(3);
		await settle();
		expect(textOf(groupsTitle)).toBe("Groups (3)");
	});
});

describe("another soundboard", () => {
	test("linked to a folder: its folder can be opened, and nothing can be added by hand", async () => {
		click(boardItem("Field"));
		await settle();
		expect(all("ms-soundboardlist ms-soundboard").map(item => item.classList.contains("selected")))
			.toEqual([false, true, false]);
		expect(soundNames()).toEqual(["Siren"]);
		expect(textOf(groupsTitle)).toBe("Groups (0)");
		expect(one<HTMLElement>("#open-folder-button").style.display).toBe("");
		expect(one<HTMLElement>("ms-soundlist .sounds-section .section-header button:last-of-type").hidden).toBe(true);
		expect(one<HTMLElement>("ms-soundlist .groups-section .section-header button:last-of-type").hidden).toBe(true);
		expect(app.callsTo("setCurrentSoundboard")).toEqual([["board-field"]]);
	});

	test("that is empty says so, and still offers the settings", async () => {
		click(boardItem("Empty"));
		await settle();
		expect(soundNames()).toEqual([]);
		expect(textOf("ms-soundlist ms-soundcontainer .info")).toBe("This soundboard has no sounds");
		expect(textOf("ms-soundlist .groups-empty")).toBe("No groups yet. Click + to create one.");
		expect(one("ms-soundlist .groups-empty").hasAttribute("hidden")).toBe(false);
		expect(one<HTMLElement>("#open-folder-button").style.display).toBe("none");
		// The settings are a command of the window, not of a soundboard.
		expect(textOf(`${settingsButton} span`)).toBe("Settings");
		one(settingsButton);
	});

	test("is shown through the search that is still open, until the search is closed", async () => {
		typeInto(one<HTMLInputElement>("#soundlist-searchbox"), "Siren");
		await settle();
		// The search is the window's, not a soundboard's: it goes on filtering the next one.
		click(boardItem("Default"));
		await settle();
		expect(all<HTMLElement>(soundItems).every(item => item.style.display === "none")).toBe(true);
		expect(all<HTMLElement>(groupRows).every(row => row.style.display === "none")).toBe(true);
		expect(textOf(soundsTitle)).toBe("Sounds (5)");

		typeInto(one<HTMLInputElement>("#soundlist-searchbox"), "");
		await settle();
		expect(all<HTMLElement>(soundItems).every(item => item.style.display === "")).toBe(true);
		expect(all<HTMLElement>(groupRows).every(row => row.style.display === "")).toBe(true);
	});
});
