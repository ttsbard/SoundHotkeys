/**
 * The window follows what the backend plays: a click asks for a launch, the copies come back
 * as events, the strip at the bottom shows where the one that plays alone is and moves it, and
 * a stop ends it. Nothing is played in the window (`05-frontend-ui.md`, task 1).
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test } from "vitest";
import MSR from "../src/renderer/msr";
import {
	all, byText, click, dragSlider, mountApp, nth, one, playSound, raise, rowOf, seed, settle, soundItem, textOf,
	type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

beforeAll(async () => {
	// Every sound lasts ten seconds; and a group plays everything it holds at once.
	const main = seed[0]!;
	app = await mountApp({
		defaultDurationMs: 10000,
		soundboards: [
			{ ...main, children: [...(main.children ?? []), { group: "All at once", uuid: "g-combine", mode: "combine", children: [{ sound: "chime", uuid: "c1" }, { sound: "bell", uuid: "c2" }] }] },
			...seed.slice(1),
		],
	});
});

afterAll(async () => {
	await app.stop();
});

beforeEach(() => {
	// Nothing of the test before is left playing, and nothing of it is in the way of a count.
	window.actions.stopAll();
	app.clearHistory();
});

const seekbar = "ms-seekbar";
const isVisible = (): boolean => one(seekbar).classList.contains("visible");
const time = (): string => textOf(`${seekbar} span`);
const position = (): number => Number(one<HTMLInputElement>(`${seekbar} input`).value);
const following = (): string[] => MSR.instance.playback.following.map(instance => instance.instanceId);
const playing = (): string[] => MSR.instance.playback.following.map(instance => instance.playableUuid);
const seekCalls = (): unknown[][] => app.callsTo("seek");
/** The slider of the strip, moved by a pointer. */
const scrub = (value: number): void => dragSlider(one(seekbar), value);
/** What the card of the sound says about it: it plays, and its switch offers the stop. */
const isCardPlaying = (name: string): boolean =>
	one(".root", soundItem(name)).classList.contains("playing");
const cardSwitchIcon = (name: string): string =>
	textOf("button.play-toggle i", soundItem(name));

describe("a sound", () => {
	// One copy, from its launch to its end: the steps follow each other on the same copy.
	test("is launched by a click, followed where the backend says it is, moved on request, and let go", () => {
		expect(following()).toEqual([]);
		expect(isVisible()).toBe(false);
		playSound("Applause");

		// Asked of the backend, by uuid: the window plays nothing itself.
		expect(app.callsTo("play")).toEqual([["s-applause"]]);
		// The launch names its copy; what plays is announced; the engine reports the copy.
		expect(app.sent.map(event => event.name)).toEqual(["play", "playing", "playbackEvent", "playbackEvent"]);
		expect(app.sentEvents("play")[0]).toMatchObject({ softError: false, data: { loops: false, devices: [{ id: "default", volume: 1 }] } });
		expect(app.sentEvents("play")[0]!.data.sounds[0]).toMatchObject({ uuid: "s-applause", path: "C:\\SoundHotkeys\\Sounds\\Applause.mp3" });
		expect(app.sentEvents("playing")[0]).toEqual(["board-default", "s-applause"]);
		const instance = following()[0];

		// One copy plays alone: the strip shows it, at its start.
		expect(playing()).toEqual(["s-applause"]);
		expect(isVisible()).toBe(true);
		expect(time()).toBe("00:00");
		expect(position()).toBe(0);
		expect(one<HTMLElement>(seekbar).style.display).toBe("");
		// The tile says it plays, and nothing else does; the soundboard says so too.
		expect(isCardPlaying("Applause")).toBe(true);
		expect(cardSwitchIcon("Applause")).toBe("stop");
		expect(isCardPlaying("Laugh")).toBe(false);
		expect(one<HTMLElement>("ms-soundboardlist ms-soundboard .title").style.fontWeight).toBe("1000");

		// Where it is comes from the backend: the window keeps no clock of its own.
		app.clearHistory();
		app.advance(2500);
		expect(time()).toBe("00:02");
		expect(position()).toBeCloseTo(0.25);
		app.advance(2500);
		expect(time()).toBe("00:05");
		expect(position()).toBeCloseTo(0.5);
		expect(seekCalls()).toEqual([]);

		// The slider of the strip moves it: asked while the slider moves, and once more where
		// it stops, at the same position.
		scrub(0.75);
		expect(seekCalls()).toEqual([[instance, 7500], [instance, 7500]]);
		expect(time()).toBe("00:07");
		// The backend reports where the copy went on from: the strip stays in step.
		app.advance(1000);
		expect(time()).toBe("00:08");
		expect(position()).toBeCloseTo(0.85);

		// Over, as the backend says: the strip steps aside, the tile and the soundboard forget it.
		app.clearHistory();
		app.endInstance(instance!);
		expect(app.sentEvents("stop")).toEqual(["s-applause"]);
		expect(following()).toEqual([]);
		expect(isVisible()).toBe(false);
		expect(isCardPlaying("Applause")).toBe(false);
		expect(cardSwitchIcon("Applause")).toBe("play_arrow");
		expect(one<HTMLElement>("ms-soundboardlist ms-soundboard .title").style.fontWeight).toBe("");
	});
});

describe("stopping", () => {
	test("the tile of the sound, with its switch or the middle button", () => {
		app.clearHistory();
		playSound("Applause");
		playSound("Laugh");
		// Two copies: none plays alone, and the strip steps aside.
		expect(following()).toHaveLength(2);
		expect(isVisible()).toBe(false);

		click(one("button.play-toggle", soundItem("Applause")));
		expect(app.callsTo("stop")).toEqual([["s-applause"]]);
		expect(playing()).toEqual(["s-laugh"]);
		// The one that is left plays alone now: the strip shows that one.
		expect(isVisible()).toBe(true);
		expect(isCardPlaying("Applause")).toBe(false);
		expect(isCardPlaying("Laugh")).toBe(true);
		expect(cardSwitchIcon("Laugh")).toBe("stop");

		// The middle button stops a sound without the page scrolling.
		soundItem("Laugh").dispatchEvent(new MouseEvent("auxclick", { button: 1, bubbles: true }));
		expect(app.callsTo("stop").at(-1)).toEqual(["s-laugh"]);
		expect(following()).toEqual([]);
		expect(isVisible()).toBe(false);
	});

	test("from the strip, for the copy it shows", () => {
		app.clearHistory();
		playSound("Drum roll");
		expect(isVisible()).toBe(true);
		click(one(`${seekbar} ms-iconbutton`));
		expect(app.callsTo("stop")).toEqual([["s-drum"]]);
		expect(following()).toEqual([]);
		expect(isVisible()).toBe(false);
		// Gone for good once the fade is over.
		return new Promise<void>(resolve => setTimeout(() => {
			expect(one<HTMLElement>(seekbar).style.display).toBe("none");
			resolve();
		}, 250));
	});

	test("everything, from the command of the action panel", () => {
		app.clearHistory();
		playSound("Applause");
		playSound("Laugh");
		playSound("Drum roll");
		expect(following()).toHaveLength(3);
		click(one("#button-stopAll"));
		expect(app.callsTo("stopAll")).toHaveLength(1);
		expect(following()).toEqual([]);
		expect(isVisible()).toBe(false);
		expect(["Applause", "Laugh", "Drum roll"].map(isCardPlaying)).toEqual([false, false, false]);
		expect(["Applause", "Laugh", "Drum roll"].map(cardSwitchIcon)).toEqual(["play_arrow", "play_arrow", "play_arrow"]);
	});
});

describe("a group", () => {
	test("shows which of its sounds the backend plays, and stops that one from its row", async () => {
		app.clearHistory();
		click(all("ms-soundlist ms-grouprow")[1]!.querySelector("button.toggle"));
		await settle();
		const tracks = all("ms-soundlist ms-grouprow")[1]!;
		// Sequence: the first child plays.
		click(tracks.querySelector("button.play"));
		expect(app.callsTo("play").at(-1)).toEqual(["g-tracks"]);
		expect(tracks.querySelector(".group-header")?.classList.contains("playing")).toBe(true);
		const first = one(":scope > .child-row", tracks.querySelector(".group-body")!);
		expect(first.classList.contains("playing")).toBe(true);
		expect(textOf("button.child-play i", first)).toBe("stop");
		// Followed as one copy: the strip shows it.
		expect(playing()).toEqual(["t1"]);
		expect(isVisible()).toBe(true);

		click(first.querySelector("button.child-play"));
		expect(app.callsTo("stop").at(-1)).toEqual(["t1"]);
		expect(tracks.querySelector(".group-header")?.classList.contains("playing")).toBe(false);
		expect(first.classList.contains("playing")).toBe(false);
		expect(textOf("button.child-play i", first)).toBe("play_arrow");
		expect(following()).toEqual([]);
	});
});

describe("a launch that fails", () => {
	/** A copy that fails to start, as the backend tells it: the report, then that nothing
	 * plays there anymore, then that the sound stopped when it was its last copy. */
	const fail = (instanceId: string, uuid: string, reason: string): void => {
		raise("playbackEvent", { failed: { instanceId, reason } });
		raise("notPlaying", ["board-default", uuid]);
		raise("stop", uuid);
	};
	const lastDialog = (): HTMLElement => all<HTMLElement>("ms-messagemodal").at(-1)!;
	const gone = (): Promise<void> => new Promise<void>(resolve => setTimeout(resolve, 350));
	const dismiss = async (): Promise<void> => {
		click(byText("button", "OK", lastDialog()));
		await gone();
	};

	test("is said by a click on a sound, with what went wrong", async () => {
		playSound("Applause");
		fail(following()[0]!, "s-applause", "The output device is gone.");
		// The copy is gone, and nothing is left playing.
		expect(following()).toEqual([]);
		expect(isVisible()).toBe(false);
		expect(isCardPlaying("Applause")).toBe(false);
		expect(textOf("h1", lastDialog())).toBe("Could not play the sound");
		expect(textOf(".modal-body p", lastDialog())).toBe("The output device is gone.");
		await dismiss();
		expect(all("ms-messagemodal")).toHaveLength(0);
	});

	test("is only heard when a hotkey asked, and not said for one sound of a group", async () => {
		// A hotkey asks softly: what it launched is launched without being thrown at the user.
		void window.actions.executeQuickAction("playRandomSound");
		const soft = following();
		expect(soft.length).toBeGreaterThan(0);
		expect(app.sentEvents("play")[0]).toMatchObject({ softError: true });
		for (const instance of MSR.instance.playback.following) fail(instance.instanceId, instance.playableUuid, "No output device.");
		expect(all("ms-messagemodal")).toHaveLength(0);
		expect(following()).toEqual([]);

		// A group launched from its row: several sounds, and a click that was not on one sound.
		click(rowOf("All at once").querySelector("button.play"));
		expect(following()).toHaveLength(2);
		fail(following()[0]!, "c1", "No output device.");
		expect(all("ms-messagemodal")).toHaveLength(0);
		// The other sound of the group goes on playing.
		expect(following()).toHaveLength(1);
		window.actions.stopAll();
	});

	test("comes as a reason from the backend, said in the language of the interface when it is known", async () => {
		// The payload is a code of the error registry: its message is under `errors.` in the catalogs.
		raise("playError", "play.fileMissing");
		expect(textOf("h1", lastDialog())).toBe("Could not play the sound");
		expect(textOf(".modal-body p", lastDialog())).toBe("The sound file is missing.");
		await dismiss();

		// A reason the catalogs know nothing about is shown as it comes.
		raise("playError", "Device \"Speakers\" is disabled.");
		expect(textOf(".modal-body p", lastDialog())).toBe("Device \"Speakers\" is disabled.");
		await dismiss();
		// Nothing was launched by any of it.
		expect(app.sentEvents("play")).toHaveLength(0);
	});
});

describe("the quick settings", () => {
	test("the overlap starts off, and the toggler asks the backend and says what it decided", () => {
		app.clearHistory();
		const overlap = one("#toggler-overlapSounds");
		// Off in a new profile: every launch stops the sound before it.
		expect(overlap.querySelector(".toggler-box")?.classList.contains("toggled")).toBe(false);
		click(overlap);
		expect(app.callsTo("executeQuickAction")).toEqual([["toggleSoundOverlap"]]);
		expect(overlap.querySelector(".toggler-box")?.classList.contains("toggled")).toBe(true);
		expect(app.savedSettings().quickActionStates.toggleSoundOverlap).toBe(true);

		// Changed from elsewhere: the toggler says so.
		window.actions.saveSettings({ quickActionStates: { toggleSoundOverlap: false } });
		expect(overlap.querySelector(".toggler-box")?.classList.contains("toggled")).toBe(false);
	});

	test("the loop asks through its own action, and the popup stays open on its switches and closes outside", () => {
		app.clearHistory();
		const loop = one("#toggler-loopSounds");
		expect(loop.querySelector(".toggler-box")?.classList.contains("toggled")).toBe(false);
		click(loop);
		expect(app.callsTo("executeQuickAction")).toEqual([["toggleSoundLooping"]]);
		expect(loop.querySelector(".toggler-box")?.classList.contains("toggled")).toBe(true);
		expect(app.savedSettings().quickActionStates.toggleSoundLooping).toBe(true);

		// A click anywhere else closes the popup, a click on a switch does not.
		click(one("#btnquicksettings"));
		expect(one("#quicksettings").classList.contains("closed")).toBe(false);
		click(loop);
		expect(one("#quicksettings").classList.contains("closed")).toBe(false);
		click(one("#soundlist-actions"));
		expect(one("#quicksettings").classList.contains("closed")).toBe(true);
		expect(nth("ms-soundlist ms-sound", 0)).toBeDefined();
	});
});
