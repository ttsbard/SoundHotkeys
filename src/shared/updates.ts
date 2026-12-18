/**
 * The wire contract of the update checks and the in-app installation
 * (`docs/roadmaps/09-updates.md`).
 *
 * The backend owns the SemVer comparison and the schedule; every command
 * returns the whole `UpdateStatusDto` snapshot, so the bubble, the card of
 * the About dialog and the settings section are always driven by one state
 * object. Check failures arrive as stable codes inside the DTO (never as
 * command rejections), and every reader maps them to one fixed, calm phrase,
 * so raw backend text never reaches the screen.
 */

/** Automatic check interval bounds, mirrored by the backend clamp (1..=7). */
export const UPDATES_MIN_INTERVAL_DAYS = 1;
export const UPDATES_MAX_INTERVAL_DAYS = 7;

/** A stable GitHub release offered to the user. */
export interface ReleaseInfoDto {
	/** Release version without the leading `v`, parseable as SemVer. */
	version: string,
	/** Release title, if the maintainer set one. */
	name: string | null,
	/** Release notes as plain text; rendered read-only, never as HTML. */
	notes: string,
	/** Release page on github.com. */
	url: string,
	/** RFC3339 publish time as reported by GitHub. */
	publishedAt: string | null,
}

/**
 * Stable code of the last failed check. Keep in sync with
 * `UpdateErrorKind::as_str` in `src-tauri/src/updates/mod.rs`.
 */
export type UpdateErrorCode = "network" | "rate_limited" | "not_found" | "parse" | "save";

/** Full update state: persisted schedule plus the last completed attempt. */
export interface UpdateStatusDto {
	currentVersion: string,
	/** The known latest release is newer than the running version. */
	updateAvailable: boolean,
	latest: ReleaseInfoDto | null,
	/**
	 * RFC3339 (UTC) of the last completed attempt (success or failure, manual
	 * included); `null` — no attempt has completed yet.
	 */
	lastAttemptAt: string | null,
	/** Stable code of the last failed attempt; `null` — it succeeded or no attempt has completed yet. */
	lastAttemptError: UpdateErrorCode | null,
	/** RFC3339 (UTC) of the last successful check, including manual ones. Unchanged by a failed attempt. */
	lastCheckAt: string | null,
	checking: boolean,
	/** Persisted one-shot check-at-process-startup switch. */
	startupCheckEnabled: boolean,
	/** Persisted periodic check switch; the selected interval is kept when off. */
	periodicCheckEnabled: boolean,
	checkIntervalDays: number,
	/** Version whose update panel the user closed. */
	dismissedVersion: string | null,
	/**
	 * In-app installation is offered for the found release: an updater public
	 * key compiled into the build, the running app living in the recorded NSIS
	 * install directory, and the updater artifact confirmed available (see
	 * `updates::install::InstallState`).
	 */
	installAvailable: boolean,
}

/**
 * The schedule of the update checks, as the settings carry it: the two
 * switches and the interval, sent whole on every save of the section.
 */
export interface UpdateSettings {
	startupCheckEnabled: boolean,
	periodicCheckEnabled: boolean,
	checkIntervalDays: number,
}

/**
 * Stable code of a failed install. Keep in sync with
 * `InstallErrorKind::as_str` in `src-tauri/src/updates/install.rs`.
 */
export type UpdateInstallErrorCode =
	| "unavailable"
	| "network"
	| "not_found"
	| "signature"
	| "filesystem"
	| "launch"
	| "no_update";

/** Pipeline stage names of the install progress event. */
export type UpdateInstallStage =
	| "checking"
	| "downloading"
	| "saving"
	| "launching"
	| "cancelled"
	| "failed";

/** Progress payload pushed by the backend install pipeline. */
export interface UpdateInstallProgressDto {
	stage: UpdateInstallStage,
	version: string | null,
	downloaded: number,
	total: number | null,
	errorCode: UpdateInstallErrorCode | null,
}

/** Locale key per stable install error code, plus the generic fallback. */
export function updateInstallErrorLocaleKey(code: string | null | undefined): string {
	switch (code) {
		case "unavailable": return "about.updates.install.errors.unavailable";
		case "network": return "about.updates.install.errors.network";
		case "not_found": return "about.updates.install.errors.notFound";
		case "signature": return "about.updates.install.errors.signature";
		case "filesystem": return "about.updates.install.errors.filesystem";
		case "launch": return "about.updates.install.errors.launch";
		case "no_update": return "about.updates.install.errors.noUpdate";
		default: return "about.updates.install.errors.generic";
	}
}

/** Locale key per pipeline stage. */
export function updateInstallStageLocaleKey(stage: UpdateInstallStage): string {
	return `about.updates.install.stage.${stage}`;
}

/**
 * Locale key of the calm plate shown for every failed check. The stable code
 * stays in the DTO and the backend log; the card deliberately shows one fixed
 * phrase instead of per-code variants.
 */
export const UPDATE_CHECK_ERROR_LOCALE_KEY = "about.updates.checkFailed";

const UPDATE_INSTALL_STAGES: readonly UpdateInstallStage[] = [
	"checking", "downloading", "saving", "launching", "cancelled", "failed",
];

const UPDATE_INSTALL_ERROR_CODES: readonly UpdateInstallErrorCode[] = [
	"unavailable", "network", "not_found", "signature", "filesystem", "launch", "no_update",
];

/**
 * Runtime guard for the install progress payload: malformed events are
 * dropped so the modal never renders unknown stages.
 */
export function parseUpdateInstallProgress(value: unknown): UpdateInstallProgressDto | null {
	if (typeof value !== "object" || value === null) return null;
	const progress = value as Record<string, unknown>;
	const stage = progress.stage;
	const errorCode = progress.errorCode;
	if (typeof stage !== "string" || !UPDATE_INSTALL_STAGES.includes(stage as UpdateInstallStage)) {
		return null;
	}
	if (errorCode !== null && !UPDATE_INSTALL_ERROR_CODES.includes(errorCode as UpdateInstallErrorCode)) {
		return null;
	}
	return {
		stage: stage as UpdateInstallStage,
		version: typeof progress.version === "string" ? progress.version : null,
		downloaded: typeof progress.downloaded === "number" ? progress.downloaded : 0,
		total: typeof progress.total === "number" ? progress.total : null,
		errorCode: (errorCode ?? null) as UpdateInstallErrorCode | null,
	};
}

function isReleaseInfo(value: unknown): value is ReleaseInfoDto {
	if (typeof value !== "object" || value === null) return false;
	const release = value as Record<string, unknown>;
	return typeof release.version === "string"
		&& typeof release.notes === "string"
		&& typeof release.url === "string"
		&& (release.name === null || typeof release.name === "string")
		&& (release.publishedAt === null || typeof release.publishedAt === "string");
}

function isUpdateErrorCode(value: unknown): value is UpdateErrorCode {
	return value === "network" || value === "rate_limited"
		|| value === "not_found" || value === "parse" || value === "save";
}

/**
 * Runtime guard for the wire payload: malformed snapshots are dropped instead
 * of partially applied, so the bubble, the card and the settings section
 * never render unknown data.
 */
export function parseUpdateStatus(value: unknown): UpdateStatusDto | null {
	if (typeof value !== "object" || value === null) return null;
	const status = value as Record<string, unknown>;
	if (typeof status.currentVersion !== "string"
		|| typeof status.updateAvailable !== "boolean"
		|| typeof status.checking !== "boolean"
		|| typeof status.startupCheckEnabled !== "boolean"
		|| typeof status.periodicCheckEnabled !== "boolean"
		|| typeof status.checkIntervalDays !== "number"
		|| typeof status.installAvailable !== "boolean"
		|| (status.latest !== null && !isReleaseInfo(status.latest))
		|| (status.lastAttemptAt !== null && typeof status.lastAttemptAt !== "string")
		|| (status.lastAttemptError !== null && !isUpdateErrorCode(status.lastAttemptError))
		|| (status.lastCheckAt !== null && typeof status.lastCheckAt !== "string")
		|| (status.dismissedVersion !== null && typeof status.dismissedVersion !== "string")) {
		return null;
	}
	return status as unknown as UpdateStatusDto;
}

/**
 * The «up to date» outcome of the last completed attempt, derived from one
 * snapshot: it needs a finished attempt (`lastAttemptAt`), no failure in it,
 * and nothing newer than the running version. Before the first attempt and
 * after a failed one nothing claims the running version is current; while a
 * new check is in flight the previous outcome stays shown until the attempt
 * that replaces it completes.
 */
export function upToDateFromStatus(snapshot: UpdateStatusDto | null): boolean {
	return snapshot !== null
		&& snapshot.lastAttemptAt !== null
		&& snapshot.lastAttemptError === null
		&& snapshot.updateAvailable === false;
}

/**
 * The release the bubble may announce: strictly newer than the running
 * version and not the version the user dismissed. The card of the About
 * dialog shows the release regardless of the dismissal.
 */
export function panelReleaseOf(snapshot: UpdateStatusDto | null): ReleaseInfoDto | null {
	if (!snapshot?.updateAvailable || !snapshot.latest) return null;
	if (snapshot.latest.version === snapshot.dismissedVersion) return null;
	return snapshot.latest;
}
