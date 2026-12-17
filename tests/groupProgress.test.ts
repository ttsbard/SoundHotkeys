/**
 * The counter of a group follows the `groupProgressChanged` events of the backend: what it
 * says for each mode, the marks of a Shuffle cycle, the reset, and what leaves it untouched
 * (`003-group-ui.md` §3 of the fork).
 */

import { afterAll, beforeAll, describe, expect, test } from "vitest";
import type { IGroupData, IGroupProgressView } from "../src/shared/models/dataInterfaces";
import {
	all, click, groupRows, mountApp, one, progressOf, raise, rowOf, seed, settle, textOf, type MockTransport,
	type MockSeedSoundboard,
} from "./helpers/app";

/** The shared library, and a group that skips while it plays. */
const main = seed[0]!;
const library: MockSeedSoundboard[] = [
	{
		...main,
		children: [
			...(main.children ?? []),
			{
				group: "Looped", uuid: "g-looped", mode: "shuffle", busyPolicy: "skipWhenPlaying",
				children: [{ sound: "loop_01", uuid: "l1" }, { sound: "loop_02", uuid: "l2" }],
			},
		],
	},
	...seed.slice(1),
];

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp({ soundboards: library, defaultDurationMs: 60000 });
	// Open every group: its rows are what gets marked.
	for (const row of all(groupRows)) click(row.querySelector("button.toggle"));
	await settle();
});

afterAll(async () => {
	await app.stop();
});

const play = (name: string): void => click(rowOf(name).querySelector("button.play"));
const played = (name: string): Array<string | undefined> =>
	all<HTMLElement>(":scope > .child-row.played", one(".group-body", rowOf(name))).map(row => row.dataset.uuid);
const children = (name: string): string[] => all<HTMLElement>(":scope > .child-row", one(".group-body", rowOf(name))).map(row => row.dataset.uuid!);
const reports = (): IGroupProgressView[] => app.sentEvents("groupProgressChanged");
const openMenu = (name: string): HTMLElement => {
	click(rowOf(name).querySelector("button.menu"));
	return one(".group-context-menu");
};
const menuItem = (menu: HTMLElement, label: string): HTMLElement | undefined =>
	all<HTMLElement>(".group-context-menu-item", menu).find(item => item.querySelector("span")?.textContent === label);

describe("the progress of a group", () => {
	test("is where the backend says it is before anything is played", () => {
		expect(all(groupRows).map(name => name.querySelector(".group-name")?.textContent))
			.toEqual(["Reactions", "Tracks", "Greetings", "Looped"]);
		// Shuffle: gone through in the current cycle, of what it holds.
		expect(progressOf("Reactions")).toBe("2/4");
		expect(played("Reactions")).toEqual(["r1", "r3"]);
		// Sequence: the position of the last one played, nothing before the first launch.
		expect(progressOf("Tracks")).toBe("0/3");
		expect(played("Tracks")).toEqual([]);
		// The other modes: only how many they hold.
		expect(progressOf("Greetings")).toBe("2");
		expect(progressOf("Looped")).toBe("0/2");
		// The play button of a group says nothing until it is pressed: no report was sent.
		expect(reports()).toHaveLength(0);
	});

	test("moves forward when a Shuffle group plays, and the rows gone through are marked", () => {
		app.clearHistory();
		play("Reactions");

		// Reported before the launch, so that the counter is right when the sound is heard.
		const order = app.sent.map(event => event.name);
		expect(order.indexOf("groupProgressChanged")).toBeLessThan(order.indexOf("play"));
		expect(app.callsTo("play")).toEqual([["g-reactions"]]);

		const report = reports().at(-1)!;
		expect(report.groupUuid).toBe("g-reactions");
		expect(report.totalCount).toBe(4);
		expect(report.playedCount).toBe(3);
		// The two gone through before, and one of the two left in the cycle.
		expect(report.playedChildUuids).toEqual(expect.arrayContaining(["r1", "r3"]));
		expect(report.playedChildUuids).toHaveLength(3);
		expect(report.playedChildUuids?.some(uuid => uuid === "r2" || uuid === "r4")).toBe(true);
		expect(progressOf("Reactions")).toBe("3/4");
		expect(played("Reactions")).toHaveLength(3);
	});

	test("ends a Shuffle cycle at N/N and starts the next one on the next launch", () => {
		play("Reactions");
		expect(progressOf("Reactions")).toBe("4/4");
		expect(played("Reactions")).toHaveLength(4);
		// Played again at N/N: a new cycle, one gone through, and never the last one twice in a row.
		const last = reports().at(-1)!.playedChildUuids!.at(-1);
		play("Reactions");
		expect(progressOf("Reactions")).toBe("1/4");
		expect(played("Reactions")).toHaveLength(1);
		expect(played("Reactions")[0]).not.toBe(last);
	});

	test("counts the positions of a Sequence group, round and round, without marking rows", () => {
		app.clearHistory();
		for (const expected of [1, 2, 3, 1]) {
			play("Tracks");
			expect(progressOf("Tracks")).toBe(`${expected}/3`);
			expect(reports().at(-1)).toMatchObject({ groupUuid: "g-tracks", playedCount: expected, totalCount: 3, playedChildUuids: [] });
			expect(played("Tracks")).toEqual([]);
		}
		// In order: the first child, then the next one each time.
		expect(app.sentEvents("stop")).toEqual([]);
		expect(reports().map(report => report.playedCount)).toEqual([1, 2, 3, 1]);
	});

	test("is only the group the report is about", () => {
		const before = all(groupRows).map(row => row.querySelector(".group-progress")?.textContent);
		raise("groupProgressChanged", { groupUuid: "g-greetings", playedCount: 0, totalCount: 5, playedChildUuids: [] });
		expect(progressOf("Greetings")).toBe("5");
		expect(all(groupRows).map(row => row.querySelector(".group-progress")?.textContent))
			.toEqual([before[0], before[1], "5", before[3]]);
		// A group the window does not show is not an error either.
		raise("groupProgressChanged", { groupUuid: "g-elsewhere", playedCount: 1, totalCount: 1, playedChildUuids: [] });
		expect(all(groupRows).map(row => row.querySelector(".group-progress")?.textContent))
			.toEqual([before[0], before[1], "5", before[3]]);
	});

	test("is reset from the menu of the group, for that group only", () => {
		app.clearHistory();
		const menu = openMenu("Reactions");
		click(menuItem(menu, "Reset progress")!);
		expect(document.querySelector(".group-context-menu")).toBeNull();
		expect(app.callsTo("resetGroupProgress")).toEqual([["g-reactions"]]);
		expect(progressOf("Reactions")).toBe("0/4");
		expect(played("Reactions")).toEqual([]);
		expect(progressOf("Tracks")).toBe("1/3");
		// Offered for Shuffle and Sequence only.
		expect(menuItem(openMenu("Tracks"), "Reset progress")).toBeDefined();
		click(one("ms-soundlist .groups-section .section-title"));
		expect(menuItem(openMenu("Greetings"), "Reset progress")).toBeUndefined();
		expect(menuItem(openMenu("Looped"), "Reset progress")).toBeDefined();
		click(one("ms-soundlist .groups-section .section-title"));
	});

	test("stays through a rename and a volume change, and clears when the mode changes", () => {
		app.clearHistory();
		play("Tracks");
		expect(progressOf("Tracks")).toBe("2/3");
		const tracks: IGroupData = { uuid: "g-tracks", name: "Tracks", volume: 1, keys: [], isGroup: true, mode: "sequence", busyPolicy: "app" };

		// Renamed, with another volume: the counter stays, and the backend reports it again.
		const renamed: IGroupData = { ...tracks, name: "Tracks, vol. 2", volume: 0.5 };
		window.actions.editPlayable(renamed);
		expect(progressOf("Tracks, vol. 2")).toBe("2/3");
		expect(reports().at(-1)).toMatchObject({ groupUuid: "g-tracks", playedCount: 2, totalCount: 3 });

		// Another mode: back to before the first launch, and shown the way that mode counts.
		const switched: IGroupData = { ...renamed, mode: "random" };
		window.actions.editPlayable(switched);
		expect(progressOf("Tracks, vol. 2")).toBe("3");
		expect(reports().at(-1)).toMatchObject({ groupUuid: "g-tracks", playedCount: 0, totalCount: 3 });
	});

	test("follows the children as they come and go", async () => {
		app.clearHistory();
		play("Reactions");
		expect(progressOf("Reactions")).toBe("1/4");
		const goneThrough = played("Reactions")[0]!;

		// A child added: one more to go through, the one gone through still counted.
		await window.actions.addSounds(
			[{ uuid: "r5", name: "reaction_05", volume: 1, keys: [], path: "C:\\reaction_05.mp3", isGroup: false }], "g-reactions", false);
		await settle();
		expect(children("Reactions")).toHaveLength(5);
		expect(progressOf("Reactions")).toBe("1/5");
		expect(reports().at(-1)).toMatchObject({ groupUuid: "g-reactions", playedCount: 1, totalCount: 5 });

		// The one gone through removed: it no longer counts. Another one removed: it still does.
		window.actions.deletePlayable(goneThrough);
		await settle();
		expect(progressOf("Reactions")).toBe("0/4");
		expect(played("Reactions")).toEqual([]);
		const other = children("Reactions")[0]!;
		window.actions.deletePlayable(other);
		await settle();
		expect(progressOf("Reactions")).toBe("0/3");
		expect(children("Reactions")).toHaveLength(3);
	});

	test("is spent once by a group that skips while it plays", () => {
		app.clearHistory();
		play("Looped");
		expect(progressOf("Looped")).toBe("1/2");
		expect(played("Looped")).toHaveLength(1);
		// Launching again while it plays changes nothing: not the counter, not the sound.
		play("Looped");
		expect(app.sentEvents("play")).toHaveLength(1);
		expect(reports()).toHaveLength(1);
		expect(progressOf("Looped")).toBe("1/2");
		// Stopped, the next launch goes on with the cycle.
		click(one("#button-stopAll"));
		play("Looped");
		expect(app.sentEvents("play")).toHaveLength(2);
		expect(progressOf("Looped")).toBe("2/2");
		expect(played("Looped")).toHaveLength(2);
	});

	test("is not spent by a sound of the group played on its own", async () => {
		await window.actions.resetGroupProgress("g-reactions");
		play("Reactions");
		// Three children are left in it by now.
		expect(progressOf("Reactions")).toBe("1/3");
		const before = reports().length;
		// A sound of the group that is not the one the group just launched: a row that is idle.
		const idle = all<HTMLElement>(":scope > .child-row", one(".group-body", rowOf("Reactions"))).find(row => !row.classList.contains("playing"))!;
		click(idle.querySelector("button.child-play"));
		expect(progressOf("Reactions")).toBe("1/3");
		expect(reports()).toHaveLength(before);
		expect(app.callsTo("play").at(-1)).toEqual([idle.dataset.uuid]);
	});
});

describe("a group with nothing to play", () => {
	test("cannot be launched from its row, and a launch from elsewhere costs nothing", async () => {
		app.clearHistory();
		window.actions.stopAll();
		app.clearHistory();
		const empty = await window.actions.createEmptyGroup("board-default", "Silence", "shuffle");
		await settle();
		const row = rowOf("Silence");
		expect(row.querySelector<HTMLButtonElement>("button.play")?.disabled).toBe(true);
		expect(textOf(".group-empty", row)).toBe("Drag files here or press + to add them.");
		// An empty group shows 0/0.
		expect(progressOf("Silence")).toBe("0/0");

		// A hotkey, say: the backend says why, and nothing else happens.
		window.actions.play(empty.uuid);
		expect(app.sentEvents("playError")).toEqual(["The group is empty."]);
		expect(app.sentEvents("play")).toHaveLength(0);
		expect(reports()).toHaveLength(0);
		expect(progressOf("Silence")).toBe("0/0");
		// Said as it comes from the backend, under a title of the interface.
		const dialog = one("ms-messagemodal");
		expect(textOf("h1", dialog)).toBe("Could not play the sound");
		expect(textOf(".modal-body p", dialog)).toBe("The group is empty.");
		expect(document.querySelector("ms-seekbar")?.classList.contains("visible")).toBe(false);
	});
});
