/**
 * What every test of the window starts from: the real page (`index.html`) brought up on a
 * `MockTransport`, the way `src/renderer/main.ts` brings it up on the real one.
 *
 * A file is one window: the elements register themselves once per document, and the
 * application keeps singletons. Vitest gives every file a document of its own.
 */

import indexHtml from "../../index.html?raw";
import { vi } from "vitest";
import { start } from "../../src/renderer/index";
import { installTransport } from "../../src/transport";
import { MockTransport, type MockSeedSoundboard, type MockTransportOptions } from "../../src/transport/mock";
import { Event as AppEvent } from "../../src/shared/events";
import type { KeyRecordingArgs, KeyRecordingSession } from "../../src/shared/interfaces";
import type { Events, EventsMap } from "../../src/shared/ipcEvents";

export { MockTransport } from "../../src/transport";
export type { MockSeedSoundboard } from "../../src/transport/mock";

/** A library with a bit of everything: sounds, a group in every mode that shows a counter,
 * a group that is part-way through a Shuffle cycle, a soundboard linked to a folder and an
 * empty one. */
export const seed: MockSeedSoundboard[] = [
	{
		name: "Default", uuid: "board-default", children: [
			{ sound: "Applause", uuid: "s-applause", keys: [59] },
			{ sound: "Laugh", uuid: "s-laugh" },
			{ sound: "Drum roll", uuid: "s-drum" },
			{ sound: "Fanfare", uuid: "s-fanfare" },
			{
				group: "Reactions", uuid: "g-reactions", mode: "shuffle", played: ["r1", "r3"], children: [
					{ sound: "reaction_01", uuid: "r1" }, { sound: "reaction_02", uuid: "r2" },
					{ sound: "reaction_03", uuid: "r3" }, { sound: "reaction_04", uuid: "r4" },
				],
			},
			{
				group: "Tracks", uuid: "g-tracks", mode: "sequence", children: [
					{ sound: "track_01", uuid: "t1" }, { sound: "track_02", uuid: "t2" }, { sound: "track_03", uuid: "t3" },
				],
			},
			{
				group: "Greetings", uuid: "g-greetings", mode: "random", children: [
					{ sound: "hello", uuid: "h1" }, { sound: "hey", uuid: "h2" },
				],
			},
		],
	},
	{ name: "Field", uuid: "board-field", linkedFolder: "C:\\Sounds\\Field", children: [{ sound: "Siren", uuid: "s-siren" }] },
	{ name: "Empty", uuid: "board-empty" },
];

/** Brings the page up. `beforeStart` runs with the transport bound and the markup in place,
 * before the window hydrates: what it launches plays while no window exists, as a hotkey
 * does while the application sits in the tray. */
export async function mountApp(
	options: MockTransportOptions = {},
	beforeStart?: (transport: MockTransport) => void | Promise<void>,
): Promise<MockTransport> {
	const transport = new MockTransport({ soundboards: seed, ...options });
	await installTransport(transport);
	// The markup of the real page. Its elements are defined by now (importing the interface
	// registers them), so they upgrade as it is written, with the events already bound.
	document.documentElement.innerHTML = indexHtml;
	await beforeStart?.(transport);
	await start(transport);
	await settle();
	return transport;
}

/** Lets what the events started run to the end: the mock answers in microtasks. */
export function settle(): Promise<void> {
	return new Promise<void>(resolve => setTimeout(resolve, 0));
}

/** The one element of the page that matches, or fails the test. */
export function one<T extends Element>(selector: string, root: ParentNode = document): T {
	const element = root.querySelector<T>(selector);
	if (!element) throw new Error(`No element matches "${selector}".`);
	return element;
}

export function all<T extends Element>(selector: string, root: ParentNode = document): T[] {
	return [...root.querySelectorAll<T>(selector)];
}

/** The n-th element that matches, or fails the test. */
export function nth<T extends Element>(selector: string, index: number, root: ParentNode = document): T {
	const element = all<T>(selector, root)[index];
	if (!element) throw new Error(`No "${selector}" number ${index}: there are ${all(selector, root).length}.`);
	return element;
}

/** Sends an event the mock has no command for, the way the backend's events reach the
 * window: through the raiser the transport is bound to. */
export function raise<K extends keyof Events>(name: K, payload: EventsMap[K]): void {
	(window.events[name] as unknown as AppEvent<EventsMap[K]>).raise(payload);
}

/** A recording session as the backend hands it out: its keys are reported by the keyboard
 * hook unless the test says there is none. */
export function recordingSession(sessionId: string, hookAvailable = true): KeyRecordingSession {
	return { sessionId, hookAvailable };
}

/** A report of a recording session in the shape of the backend: what is down while the
 * session runs, and — of the two outcomes, never both — what ends it. */
export function recordingReport(uuid: string, combination: number[], end?: "completed" | "cancelled"): KeyRecordingArgs {
	return { uuid, combination, completed: end === "completed", cancelled: end === "cancelled" };
}

/** Sends a report of a recording session the way the backend's hook does. */
export function reportRecording(uuid: string, combination: number[], end?: "completed" | "cancelled"): void {
	raise("keyRecordingProgress", recordingReport(uuid, combination, end));
}

export function byText<T extends Element>(selector: string, text: string, root: ParentNode = document): T {
	const element = all<T>(selector, root).find(candidate => candidate.textContent?.trim() === text);
	if (!element) throw new Error(`No "${selector}" has the text "${text}".`);
	return element;
}

export function click(element: Element | null | undefined): void {
	if (!element) throw new Error("Nothing to click.");
	(element as HTMLElement).click();
}

export function typeInto(input: HTMLInputElement, value: string): void {
	input.value = value;
	input.dispatchEvent(new Event("input", { bubbles: true }));
}

/** Changes a slider as a pointer would: the value is heard while it moves, saved when let go. */
export function dragSlider(slider: Element, value: number): void {
	const input = one<HTMLInputElement>("input", slider);
	input.value = String(value);
	input.dispatchEvent(new Event("input", { bubbles: true }));
	input.dispatchEvent(new Event("change", { bubbles: true }));
}

/** Holds the answers of `saveSettings`: each call reaches the backend when its holder says so,
 * in the order of the calls — a backend slower than the user. What a test asks the backend
 * itself while the answers are held waits the same way. */
export function holdSaves(): Array<() => void> {
	const holders: Array<() => void> = [];
	const save = window.actions.saveSettings;
	vi.spyOn(window.actions, "saveSettings").mockImplementation(settings => new Promise<void>((resolve, reject) => {
		holders.push(() => { save(settings).then(resolve, reject); });
	}));
	return holders;
}

/** Holds the answers of `getAudioDevices`: each call reaches the backend when its holder says
 * so — the devices are asked for when the settings open, and the form waits for them. */
export function holdDevices(): Array<() => void> {
	const holders: Array<() => void> = [];
	const list = window.actions.getAudioDevices;
	vi.spyOn(window.actions, "getAudioDevices").mockImplementation(() => new Promise((resolve, reject) => {
		holders.push(() => { list().then(resolve, reject); });
	}));
	return holders;
}

/** The text of an element, without the whitespace around it. */
export function textOf(selector: string, root: ParentNode = document): string {
	return one(selector, root).textContent?.trim() ?? "";
}

/** Picks the option of a dropdown by what it says. */
export function choose(dropdown: Element, option: string): void {
	click(byText("ms-dropdownitem", option, dropdown));
}

export const settingsButton = "#button-openSettings";
export const quitButton = "#button-quitApp";
export const groupRows = "ms-soundlist ms-grouprow";

/** The row of the group called `name`. */
export const rowOf = (name: string): HTMLElement => all<HTMLElement>(groupRows)
	.find(row => row.querySelector(".group-name")?.textContent === name)!;
export const progressOf = (name: string): string => rowOf(name).querySelector(".group-progress")?.textContent ?? "";
export const childRow = (row: Element, uuid: string): HTMLElement => all<HTMLElement>(":scope > .child-row", one(".group-body", row))
	.find(child => child.dataset.uuid === uuid)!;
export const soundItem = (name: string): HTMLElement => all<HTMLElement>("ms-soundlist ms-sound")
	.find(item => item.querySelector(".root span")?.textContent === name)!;
/** Clicks a sound the way a click on its play switch reaches it. */
export const playSound = (name: string): void => click(soundItem(name).querySelector("button.play-toggle"));

/** What the tooltip of an element says once the pointer is over it. */
export function tooltipOf(selector: string): string | undefined {
	one(selector).dispatchEvent(new MouseEvent("mouseenter"));
	return one("#tooltip-layer").lastElementChild?.textContent;
}
