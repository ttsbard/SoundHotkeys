type GroupsSortMode = "manual" | "name";

interface ISoundboardLayoutPrefs {
	splitRatio: number;
	soundsCollapsed: boolean;
	groupsCollapsed: boolean;
	groupsSortMode: GroupsSortMode;
}

interface IGroupLayoutPrefs {
	expanded: boolean;
}

interface IAppLayoutPrefs {
	sidebarWidth: number;
}

interface IUiLayoutPrefsData {
	soundboards: Record<string, Partial<ISoundboardLayoutPrefs>>;
	groups: Record<string, IGroupLayoutPrefs>;
	app: Partial<IAppLayoutPrefs>;
}

const storageKey = "uiLayoutPrefs";

const defaultSplitRatio = 0.5;
const minSplitRatio = 0.15;
const maxSplitRatio = 0.85;

const minSidebarWidth = 180;
const maxSidebarWidth = 500;

function clampSplitRatio(value: number): number {
	if (!Number.isFinite(value)) return defaultSplitRatio;
	return Math.min(maxSplitRatio, Math.max(minSplitRatio, value));
}

function toSplitRatio(value: unknown): number {
	return clampSplitRatio(typeof value === "number" ? value : defaultSplitRatio);
}

function clampSidebarWidth(value: number): number {
	if (!Number.isFinite(value)) return minSidebarWidth;
	return Math.min(maxSidebarWidth, Math.max(minSidebarWidth, value));
}

function toSidebarWidth(value: unknown): number | null {
	return typeof value === "number" ? clampSidebarWidth(value) : null;
}

function toBoolean(value: unknown): boolean {
	return value === true;
}

function toGroupsSortMode(value: unknown): GroupsSortMode {
	return value === "name" ? "name" : "manual";
}

/** Local UI layout preferences, persisted per renderer in localStorage (never synced with the main process). */
export default class UiLayoutPrefs {

	//#region Soundboard prefs

	static getSplitRatio(soundboardUuid: string): number {
		return toSplitRatio(this.getSoundboardPrefs(soundboardUuid).splitRatio);
	}

	static setSplitRatio(soundboardUuid: string, splitRatio: number): void {
		this.updateSoundboardPrefs(soundboardUuid, { splitRatio: clampSplitRatio(splitRatio) });
	}

	static getSoundsCollapsed(soundboardUuid: string): boolean {
		return toBoolean(this.getSoundboardPrefs(soundboardUuid).soundsCollapsed);
	}

	static setSoundsCollapsed(soundboardUuid: string, collapsed: boolean): void {
		this.updateSoundboardPrefs(soundboardUuid, { soundsCollapsed: collapsed });
	}

	static getGroupsCollapsed(soundboardUuid: string): boolean {
		return toBoolean(this.getSoundboardPrefs(soundboardUuid).groupsCollapsed);
	}

	static setGroupsCollapsed(soundboardUuid: string, collapsed: boolean): void {
		this.updateSoundboardPrefs(soundboardUuid, { groupsCollapsed: collapsed });
	}

	static getGroupsSortMode(soundboardUuid: string): GroupsSortMode {
		return toGroupsSortMode(this.getSoundboardPrefs(soundboardUuid).groupsSortMode);
	}

	static setGroupsSortMode(soundboardUuid: string, sortMode: GroupsSortMode): void {
		this.updateSoundboardPrefs(soundboardUuid, { groupsSortMode: sortMode });
	}

	//#endregion

	//#region App-wide prefs

	/** Saved sidebar width in px, or null when the user has never resized the sidebar. */
	static getSidebarWidth(): number | null {
		return toSidebarWidth(this.readData().app.sidebarWidth);
	}

	static setSidebarWidth(width: number): void {
		const data = this.readData();
		data.app.sidebarWidth = clampSidebarWidth(width);
		this.writeData(data);
	}

	//#endregion

	//#region Group prefs

	static isGroupExpanded(groupUuid: string): boolean {
		return this.readData().groups[groupUuid]?.expanded === true;
	}

	static setGroupExpanded(groupUuid: string, expanded: boolean): void {
		const data = this.readData();
		data.groups[groupUuid] = { expanded };
		this.writeData(data);
	}

	//#endregion

	private static getSoundboardPrefs(soundboardUuid: string): Partial<ISoundboardLayoutPrefs> {
		return this.readData().soundboards[soundboardUuid] ?? {};
	}

	private static updateSoundboardPrefs(soundboardUuid: string, update: Partial<ISoundboardLayoutPrefs>): void {
		const data = this.readData();
		const prefs = data.soundboards[soundboardUuid] ?? {};
		data.soundboards[soundboardUuid] = { ...prefs, ...update };
		this.writeData(data);
	}

	/** Reads the stored prefs, falling back to an empty structure on missing or corrupted data. */
	private static readData(): IUiLayoutPrefsData {
		const empty: IUiLayoutPrefsData = { soundboards: {}, groups: {}, app: {} };
		try {
			const raw = localStorage.getItem(storageKey);
			if (raw === null) return empty;

			const parsed = JSON.parse(raw) as Partial<IUiLayoutPrefsData>;
			return {
				soundboards: parsed.soundboards ?? {},
				groups: parsed.groups ?? {},
				app: parsed.app ?? {},
			};
		} catch {
			// Corrupted or unavailable storage: ignore and use defaults.
			return empty;
		}
	}

	private static writeData(data: IUiLayoutPrefsData): void {
		try {
			localStorage.setItem(storageKey, JSON.stringify(data));
		} catch {
			// Storage full or unavailable: layout prefs are non-critical, so ignore.
		}
	}
}
