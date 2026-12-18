import { afterAll, beforeAll, describe, expect, test } from "vitest";
import {
	all, byText, click, mountApp, one, settle, textOf, type MockTransport,
} from "./helpers/app";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp({ version: "9.9.9" });
});

afterAll(async () => {
	await app.stop();
});

const about = "ms-msmodal";
const news = "ms-newsmodal";
const isOpen = (selector: string): boolean => document.querySelector(selector) !== null;
const gone = (): Promise<void> => new Promise<void>(resolve => setTimeout(resolve, 350));
const buttonOf = (label: string): HTMLButtonElement => {
	const button = all<HTMLButtonElement>("button", one(about)).find(candidate =>
		(candidate.querySelector("span") ?? candidate).textContent?.trim() === label);
	if (!button) throw new Error(`The About dialog has no "${label}".`);
	return button;
};
const isHelpShown = (): boolean => !one(".about-help", one(about)).classList.contains("about-hidden");
const openAbout = async (): Promise<void> => {
	expect(isOpen(about)).toBe(false);
	click(one("#button-openAbout"));
	await settle();
	expect(isOpen(about)).toBe(true);
};
const closeAbout = async (): Promise<void> => {
	click(buttonOf("Close"));
	await gone();
	expect(isOpen(about)).toBe(false);
};

describe("the entries of the About dialog", () => {
	test("the button at the foot of the sidebar opens the dialog", async () => {
		expect(isOpen(about)).toBe(false);
		click(one("#button-openAbout"));
		await settle();
		expect(isOpen(about)).toBe(true);
		click(buttonOf("Close"));
		await gone();
		expect(isOpen(about)).toBe(false);
	});

	test("the titlebar icon is decorative", () => {
		click(one("#logo"));
		expect(one<HTMLElement>("#logo").tabIndex).toBe(-1);
		expect(isOpen(about)).toBe(false);
	});
});

describe("the About dialog", () => {
	test("says its version", async () => {
		await openAbout();
		// The name of the application is not translated.
		expect(textOf("h1", one(about))).toBe("SoundHotkeys");
		expect(textOf(".about-version", one(about))).toBe("Version 9.9.9");
		await closeAbout();
	});

	test("offers GitHub, Feedback, Changes and the help", async () => {
		await openAbout();
		for (const label of ["GitHub", "Feedback", "What's New", "How to use"]) {
			buttonOf(label);
		}
		await closeAbout();
	});

	test("shows the five topics of the help, and comes back to the about page", async () => {
		await openAbout();
		click(buttonOf("How to use"));
		await settle();
		// The help is a page of the same dialog, read without the network.
		expect(isOpen(about)).toBe(true);
		expect(isHelpShown()).toBe(true);
		expect(textOf("h1", one(about))).toBe("Help");
		expect(all(".about-topic h5", one(about)).map(title => title.textContent)).toEqual([
			"Add and play sounds",
			"Hotkeys",
			"Soundboards and groups",
			"Audio output and Push-to-Talk",
			"Appearance",
		]);
		for (const topic of all(".about-topic", one(about))) {
			expect(topic.querySelector("p")?.textContent).not.toBe("");
		}

		click(buttonOf("Back"));
		await settle();
		expect(isHelpShown()).toBe(false);
		expect(textOf("h1", one(about))).toBe("SoundHotkeys");
		expect(textOf(".about-version", one(about))).toBe("Version 9.9.9");
		await closeAbout();
	});

	test("opens the project and issue tracker", async () => {
		await openAbout();
		app.clearHistory();
		click(buttonOf("GitHub"));
		click(buttonOf("Feedback"));
		expect(app.callsTo("openRepo")).toHaveLength(1);
		expect(app.callsTo("openFeedback")).toHaveLength(1);
		await closeAbout();
	});

	test("opens the changes from the dialog", async () => {
		await openAbout();
		click(buttonOf("What's New"));
		await settle();
		// The news are a dialog of their own.
		expect(isOpen(news)).toBe(true);
		click(byText<HTMLButtonElement>("button", "Close", one(news)));
		await gone();
		expect(isOpen(news)).toBe(false);
		expect(isOpen(about)).toBe(false);
	});
});
