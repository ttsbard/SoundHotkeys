/**
 * The update checks on the window (`docs/roadmaps/09-updates.md`, stage 3): the bubble under
 * the title bar, the card of the About dialog, the section of the settings, and the dialog of
 * the installation. The state comes whole from the backend — the mock stages it, and the
 * pieces of the window are held against it.
 */

import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from "vitest";
import {
	all, byText, choose, click, mountApp, one, raise, settle, textOf, type MockTransport,
} from "./helpers/app";
import { backendEvents, commandNames } from "../src/transport/commands";
import type { ReleaseInfoDto, UpdateStatusDto } from "../src/shared/updates";

let app!: MockTransport;

beforeAll(async () => {
	app = await mountApp({ version: "9.9.9" });
});

afterAll(async () => {
	await app.stop();
});

/** Whatever a test before left staged, or held by a refused answer. */
beforeEach(() => {
	vi.restoreAllMocks();
	app.updateRelease = null;
	app.updateAttempt = null;
	app.updateInstallAvailable = false;
	app.installProgressQueue = [];
	app.nextInstallCancel = null;
	app.dismissedUpdateVersion = null;
});

/** A release as GitHub announces it, as the mock stages it. */
const release = (version: string): ReleaseInfoDto => ({
	version,
	name: `SoundHotkeys ${version}`,
	notes: "What is new",
	url: `https://github.com/ttsbard/SoundHotkeys/releases/tag/v${version}`,
	publishedAt: "2026-12-18T08:00:00Z",
});

/** The whole status as the backend sends it, with what the test names over it. */
const statusOf = (over: Partial<UpdateStatusDto>): UpdateStatusDto => ({
	currentVersion: "9.9.9",
	updateAvailable: false,
	latest: null,
	lastAttemptAt: null,
	lastAttemptError: null,
	lastCheckAt: null,
	checking: false,
	startupCheckEnabled: true,
	periodicCheckEnabled: false,
	checkIntervalDays: 1,
	dismissedVersion: null,
	installAvailable: false,
	...over,
});

//#region The IPC contract

describe("the update contract of the transport", () => {
	test("names the commands the backend registers", () => {
		expect(commandNames.updatesGetStatus).toBe("updates_get_status");
		expect(commandNames.updatesCheckNow).toBe("updates_check_now");
		expect(commandNames.updatesSetSchedule).toBe("updates_set_schedule");
		expect(commandNames.updatesDismiss).toBe("updates_dismiss");
		expect(commandNames.updatesInstallStart).toBe("updates_install_start");
		expect(commandNames.updatesInstallCancel).toBe("updates_install_cancel");
		expect(commandNames.openRelease).toBe("open_release");
	});

	test("lists the two events among the backend's", () => {
		expect(backendEvents).toContain("updateStatusChanged");
		expect(backendEvents).toContain("updateInstallProgress");
	});
});

//#endregion

//#region The bubble

const bubble = "#update-bubble";
const bubbleShown = (): boolean => !one<HTMLElement>(bubble).hidden;

describe("the update bubble", () => {
	test("is hidden while nothing newer is known", () => {
		expect(bubbleShown()).toBe(false);
	});

	test("says the version that is out, and hides at once on the dismissal", async () => {
		app.updateRelease = release("10.0.0");
		raise("updateStatusChanged", statusOf({
			updateAvailable: true, latest: release("10.0.0"), lastAttemptAt: "2026-12-18T08:00:00Z",
		}));
		expect(bubbleShown()).toBe(true);
		expect(textOf("#update-bubble-text")).toBe("Version 10.0.0 is available");
		expect(textOf("#update-bubble-details")).toBe("Details");

		app.clearHistory();
		click(one("#update-bubble-close"));
		await settle();
		expect(bubbleShown()).toBe(false);
		expect(app.callsTo("updatesDismiss")).toEqual([["10.0.0"]]);

		// The same release, told again, stays hidden: the dismissal is known to the backend
		// and comes back in the state it sends.
		raise("updateStatusChanged", statusOf({
			updateAvailable: true, latest: release("10.0.0"), dismissedVersion: "10.0.0",
		}));
		expect(bubbleShown()).toBe(false);

		// A newer release shows the bubble again.
		app.updateRelease = release("11.0.0");
		raise("updateStatusChanged", statusOf({ updateAvailable: true, latest: release("11.0.0") }));
		expect(bubbleShown()).toBe(true);
		expect(textOf("#update-bubble-text")).toBe("Version 11.0.0 is available");
	});

	test("takes the release down once the application has it", () => {
		// From the test before: 11.0.0 is announced.
		raise("updateStatusChanged", statusOf({
			currentVersion: "11.0.0", updateAvailable: false, latest: release("11.0.0"),
		}));
		expect(bubbleShown()).toBe(false);
	});

	test("opens the About dialog on Details", async () => {
		expect(document.querySelector("ms-msmodal")).toBeNull();
		click(one("#update-bubble-details"));
		await settle();
		expect(document.querySelector("ms-msmodal")).not.toBeNull();
		// Back the way the dialog closes: its own Close.
		click(byText<HTMLButtonElement>("button", "Close", one("ms-msmodal")));
		await new Promise<void>(resolve => setTimeout(resolve, 350));
		expect(document.querySelector("ms-msmodal")).toBeNull();
	});
});

//#endregion

//#region The card of the About dialog

const about = "ms-msmodal";
const installModal = "ms-updateinstallmodal";
const modalGone = (): Promise<void> => new Promise<void>(resolve => setTimeout(resolve, 350));
const openAbout = async (): Promise<void> => {
	click(one("#button-openAbout"));
	await settle();
	expect(document.querySelector(about)).not.toBeNull();
};
const closeAbout = async (): Promise<void> => {
	click(byText<HTMLButtonElement>("button", "Close", one(about)));
	await modalGone();
	expect(document.querySelector(about)).toBeNull();
};
/** The label the check button shows: the span of it, the icon beside it aside. */
const checkButtonLabel = (): string =>
	one(".about-updates-check span", one(about)).textContent?.trim() ?? "";
const lastCheckText = (): string => textOf(".about-updates-lastcheck", one(about));

describe("the update card of the About dialog", () => {
	test("says that nothing was checked yet, and offers the check", async () => {
		await openAbout();
		expect(lastCheckText()).toBe("Never checked");
		expect(checkButtonLabel()).toBe("Check for updates");
		await closeAbout();
	});

	test("runs a check now, and says when the last one ran", async () => {
		await openAbout();
		app.clearHistory();
		click(one(".about-updates-check", one(about)));
		await settle();
		expect(app.callsTo("updatesCheckNow")).toHaveLength(1);
		expect(lastCheckText()).not.toBe("Never checked");
		expect(checkButtonLabel()).toBe("Check for updates");
		await closeAbout();
	});

	test("says the running version is current after a clean check", async () => {
		app.updateAttempt = { at: "2026-12-18T09:00:00Z", error: null };
		await openAbout();
		expect(textOf(".about-updates-ok", one(about))).toBe("You are running the latest version");
		expect(document.querySelector(".about-updates-error")).toBeNull();
		expect(document.querySelector(".about-release")).toBeNull();
		await closeAbout();
	});

	test("keeps a failed check to a calm plate, without naming the code", async () => {
		app.updateAttempt = { at: "2026-12-18T09:30:00Z", error: "rate_limited" };
		await openAbout();
		expect(textOf(".about-updates-error", one(about)))
			.toBe("The update check failed. Check the connection and try again.");
		expect(document.querySelector(".about-updates-ok")).toBeNull();
		await closeAbout();
	});

	test("shows the release it found, and opens its page on GitHub", async () => {
		app.updateRelease = release("10.0.0");
		app.updateAttempt = { at: "2026-12-18T10:00:00Z", error: null };
		await openAbout();
		expect(textOf(".about-release-title", one(about))).toBe("Version 10.0.0 is available");
		expect(textOf(".about-release-notes", one(about))).toBe("What is new");

		app.clearHistory();
		click(one(".about-release-head button", one(about)));
		await settle();
		expect(app.callsTo("openRelease")).toEqual([[
			"https://github.com/ttsbard/SoundHotkeys/releases/tag/v10.0.0",
		]]);
		await closeAbout();
	});

	test("offers the installation when the build can, and opens its dialog", async () => {
		app.updateRelease = release("10.0.0");
		app.updateAttempt = { at: "2026-12-18T10:00:00Z", error: null };
		app.updateInstallAvailable = true;
		await openAbout();
		click(one(".about-release-install", one(about)));
		await settle();
		expect(document.querySelector(installModal)).not.toBeNull();
		expect(app.callsTo("updatesInstallStart")).toHaveLength(1);
		// The About dialog stays behind the dialog of the installation.
		expect(document.querySelector(about)).not.toBeNull();

		// Given up from the backend: the dialog of the installation goes away alone.
		raise("updateInstallProgress", {
			stage: "cancelled", version: "10.0.0", downloaded: 0, total: null, errorCode: null,
		});
		await modalGone();
		expect(document.querySelector(installModal)).toBeNull();
		await closeAbout();
	});
});

//#endregion

//#region The dialog of the installation

	describe("the dialog of the installation", () => {
		/** Opens the About dialog, starts the installation on its release card, and leaves the
		 * About dialog: the dialog of the installation is tested on its own. */
		const openInstall = async (): Promise<void> => {
			app.updateRelease = release("10.0.0");
			app.updateAttempt = { at: "2026-12-18T10:00:00Z", error: null };
			app.updateInstallAvailable = true;
			await openAbout();
			click(one(".about-release-install", one(about)));
			await settle();
			expect(document.querySelector(installModal)).not.toBeNull();
			// Back, the way the dialog closes: the pipeline runs on its own.
			click(byText<HTMLButtonElement>("button", "Close", one(about)));
			await modalGone();
			expect(document.querySelector(about)).toBeNull();
		};

		test("follows the stages the pipeline reports, and the size of the download", async () => {
			await openInstall();

			// The first stage the start answered with is what the dialog opens on; the rest is
			// heard as events.
			raise("updateInstallProgress", {
				stage: "downloading", version: "10.0.0", downloaded: 512, total: 1024, errorCode: null,
			});
			expect(textOf("h1", one(installModal))).toBe("Update to 10.0.0");
			expect(textOf(".update-install-stage", one(installModal))).toBe("Downloading the installer…");
			expect(one<HTMLElement>(".update-install-bar", one(installModal)).style.width).toBe("50%");
			expect(textOf(".update-install-stats", one(installModal))).toContain("50%");

			// Committed past the download: the buttons are gone, and Escape does nothing.
			raise("updateInstallProgress", {
				stage: "saving", version: "10.0.0", downloaded: 1024, total: 1024, errorCode: null,
			});
			expect(all("button", one(installModal))).toHaveLength(0);
			document.dispatchEvent(new KeyboardEvent("keyup", { key: "Escape", bubbles: true }));
			expect(document.querySelector(installModal)).not.toBeNull();

			raise("updateInstallProgress", {
				stage: "cancelled", version: "10.0.0", downloaded: 0, total: null, errorCode: null,
			});
			await modalGone();
			expect(document.querySelector(installModal)).toBeNull();
		});

		test("cancels a download that is still on its way", async () => {
			await openInstall();
			raise("updateInstallProgress", {
				stage: "downloading", version: "10.0.0", downloaded: 512, total: 1024, errorCode: null,
			});

			// Nothing cancellable anymore: the answer is `null`, and the dialog stays.
			app.clearHistory();
			click(byText<HTMLButtonElement>("button", "Cancel", one(installModal)));
			await settle();
			expect(app.callsTo("updatesInstallCancel")).toHaveLength(1);
			expect(document.querySelector(installModal)).not.toBeNull();

			// The backend gave it up: the `cancelled` progress closes the dialog.
			app.nextInstallCancel = {
				stage: "cancelled", version: "10.0.0", downloaded: 0, total: null, errorCode: null,
			};
			click(byText<HTMLButtonElement>("button", "Cancel", one(installModal)));
			await modalGone();
			expect(document.querySelector(installModal)).toBeNull();
		});

		test("says a failure calmly, and offers a retry", async () => {
			await openInstall();
			raise("updateInstallProgress", {
				stage: "failed", version: "10.0.0", downloaded: 0, total: null, errorCode: "signature",
			});
			expect(textOf(".update-install-error", one(installModal)))
				.toBe("The installer signature did not verify.");
			expect(one(".update-install-bar", one(installModal)).parentElement?.hidden).toBe(true);

			// A retry the backend refuses before it started: the stable code of the envelope is
			// said, and a busy one is the generic failure, like every code the dialog has no
			// line of its own for.
			app.clearHistory();
			app.failNext("updatesInstallStart", {
				code: "updates.busy", message: "an update installation is already running", retryable: false,
			});
			click(byText<HTMLButtonElement>("button", "Retry", one(installModal)));
			await settle();
			expect(app.callsTo("updatesInstallStart")).toHaveLength(1);
			expect(textOf(".update-install-error", one(installModal))).toBe("The update installation failed.");

			// The failure is dismissed, and the dialog goes away with it.
			click(byText<HTMLButtonElement>("button", "Close", one(installModal)));
			await modalGone();
			expect(document.querySelector(installModal)).toBeNull();
		});
	});

//#endregion

//#region The section of the settings

const form = "ms-settings";
const isDisabled = (element: Element): boolean => element.classList.contains("disabled");
const selectedOf = (dropdown: Element): string => dropdown.querySelector(".dropdown-text")?.textContent ?? "";
const togglerOf = (label: string): Element => byText("ms-toggler", label, one(form));
const isOn = (toggler: Element): boolean => toggler.querySelector(".toggler-box")?.classList.contains("toggled") ?? false;
const lastSavePatch = (): Record<string, unknown> => {
	const calls = app.callsTo("saveSettings");
	return calls[calls.length - 1]?.[0] as Record<string, unknown>;
};

describe("the update section of the settings", () => {
	test("shows the schedule as it is saved", async () => {
		click(one("#button-openSettings"));
		await settle();
		expect(isOn(togglerOf("Check at startup"))).toBe(true);
		expect(isOn(togglerOf("Check periodically"))).toBe(false);
		const interval = all(`${form} ms-dropdown`, one(form)).at(-1)!;
		expect(isDisabled(interval)).toBe(true);
	});

	test("saves the section whole, with the switch over it", async () => {
		click(togglerOf("Check periodically"));
		await settle();
		expect(lastSavePatch()).toEqual({
			updates: { startupCheckEnabled: true, periodicCheckEnabled: true, checkIntervalDays: 1 },
		});
	});

	test("sets the interval while the periodic check is on, and keeps it while off", async () => {
		const interval = all(`${form} ms-dropdown`, one(form)).at(-1)!;
		expect(isDisabled(interval)).toBe(false);
		expect(selectedOf(interval)).toBe("1 day");
		expect(all("ms-dropdownitem", interval).map(item => item.textContent)).toEqual([
			"1 day", "2 days", "3 days", "4 days", "5 days", "6 days", "7 days",
		]);

		choose(interval, "3 days");
		await settle();
		expect(lastSavePatch()).toEqual({
			updates: { startupCheckEnabled: true, periodicCheckEnabled: true, checkIntervalDays: 3 },
		});

		// Off: the selector is out of use, and keeps what it had.
		click(togglerOf("Check periodically"));
		await settle();
		expect(isDisabled(interval)).toBe(true);
		expect(selectedOf(interval)).toBe("3 days");
	});

	test("turns the startup check off, and the telling of the backend follows", async () => {
		click(togglerOf("Check at startup"));
		await settle();
		expect(lastSavePatch()).toEqual({
			updates: { startupCheckEnabled: false, periodicCheckEnabled: false, checkIntervalDays: 3 },
		});
	});
});

//#endregion
