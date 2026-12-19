/**
 * How the settings are saved (`docs/roadmaps/06-settings-gemini.md`, task 1): as soon as a field
 * changes, and that field alone.
 *
 * One write is on its way at a time. What changes meanwhile waits here, field by field — of a
 * field that changes again, the last value is the one that goes — and is written as one patch
 * once the write on its way is done. A write the backend refuses saves nothing of its patch:
 * the form puts the fields back to what is saved, unless they changed again meanwhile
 * (`settingsForm.ts`).
 *
 * The queue is the window's, not the form's: a write on its way, and what waits behind it, go
 * on while the form is closed, and are written before the window goes away (`flush`, which the
 * shell asks for with `flushRequested`).
 *
 * The quick actions are one field of the settings, a map the backend replaces whole
 * (`save_settings` of `commands/settings.rs`). For the queue each action is a field of its own:
 * a change says which action got which keys, and a write that carries any of them carries the
 * whole map, the other actions as they are saved.
 */

import { Event, type ExposedEvent } from "../../shared/events";
import type { ISettingsData, OptionalSettings } from "../../shared/models/dataInterfaces";
import { actionKeys, actionNames, type ActionName } from "../../shared/quickActions";

/** The fields of the settings the settings form writes, by name. The folder the sounds are in
 * is not among them: it is changed only by the transfer of the sounds
 * (`docs/roadmaps/10-folders.md`), and the form only follows what that says of it. */
export type SettingsField =
	| "locale"
	| "theme"
	| "mainDevice"
	| "secondaryDevice"
	| "mainDeviceVolume"
	| "secondaryDeviceVolume"
	| "pttKeys"
	| "closeAction"
	| "minimizeToTaskbar"
	| "startOnWindowsLogin"
	| "startMinimizedToTray"
	| "processKeysOnRelease"
	| "zoomFactor"
	| "updates";

/** A change of the settings: the fields it names, and no others. The quick actions are named
 * by action: `{ quickActionKeys: { stopSounds: [59] } }` binds Stop all sounds and touches no
 * other action; an empty list unbinds. */
export type SettingsChange = Partial<Pick<ISettingsData, SettingsField>> & {
	quickActionKeys?: Partial<Record<ActionName, number[]>>;
};

/** A write the backend refused: nothing of its patch is saved. */
export interface SettingsRefusal {
	/** What went out: each field with the value it was to save. */
	patch: OptionalSettings;
	/** What the command rejected with. */
	error: unknown;
}

/** Whether two lists of keys bind the same combination, in the same order. Anything that is
 * no list differs from a list; two values that are no lists differ unless they are equal. */
export function sameKeys(a: readonly number[] | undefined, b: readonly number[] | undefined): boolean {
	if (a === b) return true;
	if (a === undefined || b === undefined || !Array.isArray(a) || !Array.isArray(b)) return false;
	return a.length === b.length && a.every((key, index) => key === b[index]);
}

/** Whether a value is the one a field is saved with: a list of keys by what it holds. */
function isSavedValue(saved: unknown, value: unknown): boolean {
	if (saved === value) return true;
	return sameKeys(saved as number[] | undefined, value as number[] | undefined);
}

/** The key under which a field waits: a plain field by its name, an action by its own. */
function keyOf(field: SettingsField | "quickActionKeys", action?: ActionName): string {
	return action === undefined ? field : `quickActionKeys.${action}`;
}

/** A change of one field: the value it is to save, and a promise that says when it is. */
class Change {
	private settle: ((error?: unknown) => void) | null = null;
	readonly done: Promise<void>;

	constructor(readonly value: unknown) {
		this.done = new Promise<void>((resolve, reject) => {
			this.settle = error => {
				if (error === undefined) resolve();
				else reject(error);
			};
		});
		// A refusal is told by the queue (`onRefused`): a rejection nobody waits for is not an
		// error of the window's.
		this.done.catch(() => undefined);
	}

	/** Saved, or refused with what refused the write that carried it. */
	finish(error?: unknown): void {
		const settle = this.settle;
		this.settle = null;
		settle?.(error);
	}

	/** Never written, because a newer value of the field took its place before a write carried
	 * it: settled as the write that carried that one is. What waits for the change waits for
	 * the field to be saved as last asked, not for this value in particular. */
	follow(next: Change): void {
		next.done.then(() => this.finish(), (error: unknown) => this.finish(error));
	}
}

export class SettingsQueue {
	private saved: ISettingsData | null = null;
	/** What is not written yet because a write is on its way, by field. */
	private readonly waiting = new Map<string, Change>();
	/** The write on its way: its fields, and the patch that went out. */
	private onItsWay: { fields: Map<string, Change>, patch: OptionalSettings } | null = null;
	private readonly idleAgain: Array<() => void> = [];

	private readonly _refused = new Event<SettingsRefusal>();
	/** Raised when a write was refused: nothing of its patch is saved. */
	public get onRefused(): ExposedEvent<SettingsRefusal> { return this._refused.expose(); }

	/** The settings as the backend last told them: what every patch starts from, and what a
	 * refused write puts a field back to. Null until the window was told once. */
	public get confirmed(): ISettingsData | null { return this.saved; }

	/** Whether nothing is on its way and nothing waits. */
	public get isIdle(): boolean { return this.onItsWay === null && this.waiting.size === 0; }

	/** Tells the settings as the backend has them (`settingsChanged`, or the content the window
	 * started with). */
	public confirm(settings: ISettingsData): void {
		this.saved = settings;
	}

	/** The change of the field that is not saved yet, if there is one: what the form is to
	 * show for it, and what a telling from elsewhere is not to overwrite. */
	private changeOf(field: SettingsField | "quickActionKeys", action?: ActionName): Change | undefined {
		const key = keyOf(field, action);
		return this.waiting.get(key) ?? this.onItsWay?.fields.get(key);
	}

	/** Whether the field changed and is not saved yet. */
	public isPending(field: SettingsField | "quickActionKeys", action?: ActionName): boolean {
		return this.changeOf(field, action) !== undefined;
	}

	public pendingValue<K extends SettingsField>(field: K): ISettingsData[K] | undefined;
	public pendingValue(field: "quickActionKeys", action: ActionName): number[] | undefined;
	public pendingValue(field: SettingsField | "quickActionKeys", action?: ActionName): unknown {
		return this.changeOf(field, action)?.value;
	}

	/** The keys of every quick action as they are to be taken as binding: what is saved, with
	 * what changed and is not saved yet over it. An action without a hotkey has no entry. */
	public quickActionKeys(): Partial<Record<ActionName, number[]>> {
		const keys: Partial<Record<ActionName, number[]>> = { ...this.saved?.quickActionKeys };
		for (const action of actionNames) {
			const changed = this.changeOf("quickActionKeys", action);
			if (changed === undefined) continue;
			const value = changed.value as number[];
			if (value.length > 0) keys[action] = [...value];
			else delete keys[action];
		}
		return keys;
	}

	/** Saves the change: only the fields it names, and of those only the ones that are not
	 * saved as that already. Resolves once a write carrying the change went through — a value
	 * that a newer one of the same field replaced before it was written included, settled by
	 * the write that carried the newer one. Rejects when such a write was refused: the
	 * rejection is the caller's to use, or to leave. */
	public push(change: SettingsChange): Promise<void> {
		const done: Promise<void>[] = [];
		let toWrite = false;
		const add = (field: SettingsField | "quickActionKeys", action: ActionName | undefined, value: unknown): void => {
			const key = keyOf(field, action);
			const pending = this.changeOf(field, action);
			if (pending !== undefined) {
				// A change of the field is not saved yet. Set to the value it is to save as
				// already: nothing more to write, and it is done when that change is. Set to
				// another value — the one saved now included, which that change is about to
				// replace — it waits for that change, or takes the place of the one waiting.
				if (isSavedValue(pending.value, value)) {
					done.push(pending.done);
					return;
				}
			} else if (this.saved !== null && isSavedValue(this.savedValueOf(field, action), value)) {
				// Saved as that already.
				done.push(Promise.resolve());
				return;
			}
			const created = new Change(value);
			// The value this replaces was never written, and never will be.
			this.waiting.get(key)?.follow(created);
			this.waiting.set(key, created);
			done.push(created.done);
			toWrite = true;
		};
		for (const [field, value] of Object.entries(change)) {
			if (field === "quickActionKeys") {
				for (const [action, keys] of Object.entries(change.quickActionKeys ?? {})) {
					add("quickActionKeys", action as ActionName, [...keys]);
				}
			} else {
				add(field as SettingsField, undefined, value);
			}
		}
		if (toWrite) this.write();
		const written = Promise.all(done).then(() => undefined);
		// A refusal is told by the queue: a rejection nobody waits for is not an error of the
		// window's.
		written.catch(() => undefined);
		return written;
	}

	/** What the backend was last told to have the field. */
	private savedValueOf(field: SettingsField | "quickActionKeys", action?: ActionName): unknown {
		if (this.saved === null) return undefined;
		if (action !== undefined) return actionKeys(this.saved, action);
		if (field === "quickActionKeys") return this.saved.quickActionKeys;
		return this.saved[field];
	}

	/** The patch of a write: each waiting field with its value. The quick actions go as the
	 * whole map, the actions that did not change as they are saved. */
	private patchOf(fields: Map<string, Change>): OptionalSettings {
		const patch: Record<string, unknown> = {};
		let quickActions: Partial<Record<ActionName, number[]>> | null = null;
		for (const [key, change] of fields) {
			const dot = key.indexOf(".");
			if (dot < 0) {
				patch[key] = change.value;
				continue;
			}
			quickActions ??= { ...this.saved?.quickActionKeys };
			const action = key.slice(dot + 1) as ActionName;
			const keys = change.value as number[];
			if (keys.length > 0) quickActions[action] = keys;
			else delete quickActions[action];
		}
		if (quickActions !== null) patch.quickActionKeys = quickActions;
		return patch;
	}

	/** Starts a write when none is on its way and something waits. */
	private write(): void {
		if (this.onItsWay !== null || this.waiting.size === 0) return;
		const fields = new Map(this.waiting);
		this.waiting.clear();
		const patch = this.patchOf(fields);
		// On its way from before it is asked: a backend may answer before returning.
		this.onItsWay = { fields, patch };
		let answer: Promise<void>;
		try {
			answer = window.actions.saveSettings(patch);
		} catch (error) {
			this.settled(fields, patch, error);
			return;
		}
		answer.then(() => this.settled(fields, patch, undefined), (error: unknown) => this.settled(fields, patch, error));
	}

	/** The write is done: its fields are saved, or are not and are said to be refused. */
	private settled(fields: Map<string, Change>, patch: OptionalSettings, error: unknown): void {
		this.onItsWay = null;
		for (const change of fields.values()) change.finish(error);
		try {
			if (error === undefined) this.noteSaved(fields);
			else this._refused.raise({ patch, error });
		} finally {
			this.write();
			if (this.isIdle) {
				for (const idle of this.idleAgain.splice(0)) idle();
			}
		}
	}

	/** Takes the fields as saved with what the write carried: the telling of it
	 * (`settingsChanged`) says the same, and comes before the answer — but what the next patch
	 * starts from is not to depend on the order the two arrive in. */
	private noteSaved(fields: Map<string, Change>): void {
		if (this.saved === null) return;
		const saved: ISettingsData = { ...this.saved };
		let quickActions = false;
		for (const [key, change] of fields) {
			const dot = key.indexOf(".");
			if (dot < 0) {
				(saved as unknown as Record<string, unknown>)[key] = change.value;
				continue;
			}
			if (!quickActions) {
				saved.quickActionKeys = { ...saved.quickActionKeys };
				quickActions = true;
			}
			const action = key.slice(dot + 1) as ActionName;
			const keys = change.value as number[];
			if (keys.length > 0) saved.quickActionKeys[action] = keys;
			else delete saved.quickActionKeys[action];
		}
		this.saved = saved;
	}

	/** Writes everything that waits. Resolves once nothing is on its way and nothing waits: a
	 * refusal on the way is told like any other (`onRefused`). What the window goes away with
	 * is handed over by this (`flushRequested`). */
	public flush(): Promise<void> {
		this.write();
		if (this.isIdle) return Promise.resolve();
		return new Promise<void>(resolve => { this.idleAgain.push(resolve); });
	}
}
