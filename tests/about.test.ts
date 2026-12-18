/**
 * «О программе»: the logo and the button at the foot of the sidebar open the same dialog;
 * the dialog says the version and what the application is; the short help is read without
 * the network and leads back; a refused check for updates does not break the reading, and a
 * downloaded update is installed from the button of the check.
 */

import { afterAll, beforeAll, describe, expect, test } from "vitest";
import {
	all, byText, click, mountApp, one, settle, textOf, tooltipOf, type MockTransport,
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
/** Lets a closed dialog finish closing (the animation gives it 300 ms at most). */
const gone = (): Promise<void> => new Promise<void>(resolve => setTimeout(resolve, 350));
/** A button of the dialog by what it says: a button with an icon carries its name in a
 * span of its own. */
const buttonOf = (label: string): HTMLButtonElement => {
	const button = all<HTMLButtonElement>("button", one(about)).find(candidate =>
		(candidate.querySelector("span") ?? candidate).textContent?.trim() === label);
	if (!button) throw new Error(`The About dialog has no "${label}".`);
	return button;
};
const updateInfo = (): string => textOf(".about-update-info", one(about));
const isHelpShown = (): boolean => !one(".about-help", one(about)).classList.contains("about-hidden");
/** Opens the dialog by the button at the foot of the sidebar. */
const openAbout = async (): Promise<void> => {
	expect(isOpen(about)).toBe(false);
	click(one("#button-openAbout"));
	await settle();
	expect(isOpen(about)).toBe(true);
};
/** Leaves with the Close of the footer. */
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

	test("the logo opens the same dialog", async () => {
		click(one("#logo"));
		await settle();
		expect(isOpen(about)).toBe(true);
		click(buttonOf("Close"));
		await gone();
		expect(isOpen(about)).toBe(false);
	});

	test("the logo says About and the version of the application, in the tooltip and for the reader", () => {
		expect(tooltipOf("#logo")).toBe("About SoundHotkeys v9.9.9");
		expect(one("#logo").getAttribute("aria-label")).toBe("About SoundHotkeys v9.9.9");
	});
});

describe("the About dialog", () => {
	test("says its version and describes the application", async () => {
		await openAbout();
		// The name of the application is not translated.
		expect(textOf("h1", one(about))).toBe("SoundHotkeys");
		expect(textOf(".about-version", one(about))).toBe("Version 9.9.9");
		expect(textOf(".about-description", one(about)))
			.toBe("Trigger sounds with hotkeys in games, voice chats, and streams. Organize sounds into soundboards and groups, assign shortcuts, and choose where audio plays.");
		await closeAbout();
	});

	test("offers GitHub, Feedback, Changes, the update check and the help", async () => {
		await openAbout();
		for (const label of ["GitHub", "Feedback", "What's New", "Check for updates", "How to use"]) {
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

	test("says so when the check for updates fails, and can be taken again", async () => {
		await openAbout();
		app.clearHistory();
		app.failNext("checkUpdate");
		click(buttonOf("Check for updates"));
		await settle();
		// The dialog is whole, and says what happened instead of throwing.
		expect(isOpen(about)).toBe(true);
		expect(updateInfo()).toBe("The update could not be checked. Try again later.");

		click(buttonOf("Check for updates"));
		await settle();
		expect(updateInfo()).toBe("You have the latest version.");
		await closeAbout();
	});

	test("installs a downloaded update from the button of the check", async () => {
		await openAbout();
		app.clearHistory();
		app.updateState = "downloaded";
		click(buttonOf("Check for updates"));
		await settle();
		expect(updateInfo()).toBe("The update is ready. Restart to install it.");
		expect(app.callsTo("installUpdate")).toHaveLength(0);

		click(buttonOf("Restart"));
		await settle();
		expect(app.callsTo("installUpdate")).toHaveLength(1);
		app.updateState = "upToDate";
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

describe("the About dialog in Russian", () => {
	test("the logo tooltip follows the language", async () => {
		window.actions.saveSettings({ locale: "ru" });
		await settle();
		expect(tooltipOf("#logo")).toBe("О программе SoundHotkeys v9.9.9");

		window.actions.saveSettings({ locale: "en" });
		await settle();
		expect(tooltipOf("#logo")).toBe("About SoundHotkeys v9.9.9");
	});
});
