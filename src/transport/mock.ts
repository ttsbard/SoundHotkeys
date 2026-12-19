/**
 * The transport of a window that is not inside Tauri: the whole application, in memory.
 *
 * It lets the interface be developed in a browser (`npm run dev`) and tested without the
 * Rust backend. It keeps soundboards, groups, settings and what plays the way the backend
 * does, sends the same events in the same order, and refuses a command the way Tauri does:
 * with a plain `CommandErrorDto`, never with an `Error`.
 *
 * No sound comes out of it. A launch starts a copy on a simulated clock: `advance()` moves it,
 * and with `simulatePlayback` the clock runs on its own.
 */

import englishCatalog from "../../locales/en.json";
import russianCatalog from "../../locales/ru.json";
import newsHtml from "../res/news.html?raw";
import type { Actions } from "../shared/ipcActions";
import { actionsKeys } from "../shared/ipcActions";
import type { Events, EventsMap } from "../shared/ipcEvents";
import type { INameNode, IPlayableArgs, UpdaterState } from "../shared/interfaces";
import type { CommandErrorDto } from "../ipc/commandError";
import type { LocalizationSnapshot } from "../i18n";
import {
	UPDATES_MAX_INTERVAL_DAYS, UPDATES_MIN_INTERVAL_DAYS,
	type UpdateErrorCode, type UpdateInstallProgressDto, type ReleaseInfoDto, type UpdateStatusDto,
} from "../shared/updates";
import { validSoundExts } from "../shared/sharedUtils";
import type {
	Audio, AudioDeviceInfo, GroupBusyPolicy, GroupMode, IGroupData, IGroupProgressView,
	IInitialContent, ISoundData, ISettingsData, ISoundboardData, PlaybackEvent,
	SoundsTransferPrepareInfo, SoundsTransferProgressDto, SoundsTransferResult, StorageInfo,
} from "../shared/models/dataInterfaces";
import { actionDefaults, actionNames, actionState } from "../shared/quickActions";
import type { Transport, TransportEventSink } from "../transport";

//#region The library

type NodeData = ISoundData | IGroupData;

interface MockNode {
	data: NodeData;
	children: MockNode[];
	parent: MockContainer | null;
}

interface MockBoard {
	data: ISoundboardData;
	children: MockNode[];
}

/** Anything that holds playables: a soundboard or a group. */
type MockContainer = MockBoard | MockNode;

type GroupNode = MockNode & { data: IGroupData };

function isBoard(container: MockContainer): container is MockBoard {
	return "linkedFolder" in container.data;
}

function isGroup(node: MockNode): node is GroupNode {
	return node.data.isGroup;
}

/** A sound of a seeded library. `path` defaults to `<default move path>/<name>.mp3`. */
export interface MockSeedSound {
	sound: string;
	uuid?: string;
	keys?: number[];
	volume?: number;
	path?: string;
}

/** A group of a seeded library. `played` holds the uuids of the children that already
 * played: the ones gone through in the current cycle for Shuffle, the last one for Sequence. */
export interface MockSeedGroup {
	group: string;
	uuid?: string;
	mode?: GroupMode;
	busyPolicy?: GroupBusyPolicy;
	keys?: number[];
	volume?: number;
	played?: string[];
	children: MockSeedNode[];
}

export type MockSeedNode = MockSeedSound | MockSeedGroup;

export interface MockSeedSoundboard {
	name: string;
	uuid?: string;
	keys?: number[];
	volume?: number;
	linkedFolder?: string | null;
	children?: MockSeedNode[];
}

export interface MockTransportOptions {
	soundboards?: MockSeedSoundboard[];
	currentSoundboardUuid?: string;
	settings?: Partial<ISettingsData>;
	devices?: AudioDeviceInfo[];
	/** Runs the clock of the copies on its own, a progress report every `tickMs`: for the dev
	 * server. Tests move time with `advance()`. */
	simulatePlayback?: boolean;
	tickMs?: number;
	/** How long a sound lasts when `setDuration()` said nothing about it. */
	defaultDurationMs?: number;
	version?: string;
	/** The number of the latest changelog; the news open at start while the user has not
	 * seen it. 0 opens nothing. */
	latestWithLog?: number;
	/** Whether the keyboard hook reports the keys of a recording session, as it does when it
	 * started. Without it the window reads the keys itself. */
	hookAvailable?: boolean;
}

/** What a group remembers between two launches. */
interface GroupProgressState {
	/** Index of the child Sequence played last, -1 before the first launch. */
	sequenceIndex: number;
	/** Uuids of the children that played in the current cycle. */
	played: string[];
	/** What is left of the current Shuffle cycle. */
	order: string[];
}

interface MockInstance {
	instanceId: string;
	leaf: MockNode;
	positionMs: number;
	durationMs: number;
}

function clone<T>(value: T): T {
	return structuredClone(value);
}

function newId(): string {
	return crypto.randomUUID();
}

function fileName(path: string): string {
	return path.split(/[\\/]/).pop() ?? path;
}

function extension(path: string): string {
	return path.includes(".") ? (path.split(".").pop() ?? "").toLowerCase() : "";
}

function shuffle(items: string[]): string[] {
	const copy = [...items];
	for (let i = copy.length - 1; i > 0; i--) {
		const j = Math.floor(Math.random() * (i + 1));
		[copy[i], copy[j]] = [copy[j]!, copy[i]!];
	}
	return copy;
}

/** The defaults of a new profile (`SettingsData::default()` of `ms-core`). */
function defaultSettings(): ISettingsData {
	return {
		closeAction: "tray",
		minimizeToTaskbar: true,
		startOnWindowsLogin: false,
		startMinimizedToTray: false,
		mainDevice: "default",
		secondaryDevice: "",
		mainDeviceVolume: 1,
		secondaryDeviceVolume: 1,
		selectedSoundboard: 0,
		latestLogViewed: 0,
		showSoundDragTutorial: true,
		soundsLocation: "",
		pttKeys: [],
		processKeysOnRelease: false,
		windowSize: [],
		windowPosition: [],
		windowIsMaximized: false,
		quickActionKeys: {},
		quickActionStates: Object.fromEntries(
			actionNames.map(name => [name, actionDefaults[name] ?? false])),
		locale: "en",
		theme: "dark",
		zoomFactor: 1,
		updates: { startupCheckEnabled: true, periodicCheckEnabled: false, checkIntervalDays: 1 },
	};
}

function defaultDevices(): AudioDeviceInfo[] {
	return [
		{ id: "Speakers", name: "Speakers", isDefault: true },
		{ id: "Headphones", name: "Headphones", isDefault: false },
		{ id: "CABLE Input", name: "CABLE Input", isDefault: false },
	];
}

/** What the dev server opens with: a board with sounds and groups in every mode, and an
 * empty one. */
const demoLibrary: MockSeedSoundboard[] = [
	{
		name: "Default",
		uuid: "board-default",
		children: [
			{ sound: "Applause", uuid: "s-applause", keys: [59] },
			{ sound: "Laugh", uuid: "s-laugh", keys: [60] },
			{ sound: "Drum roll", uuid: "s-drum", keys: [61] },
			{ sound: "Fanfare", uuid: "s-fanfare", keys: [62] },
			{
				group: "Reactions", uuid: "g-reactions", mode: "shuffle", keys: [29, 49],
				played: ["r1", "r3"],
				children: [
					{ sound: "reaction_01", uuid: "r1" }, { sound: "reaction_02", uuid: "r2" },
					{ sound: "reaction_03", uuid: "r3" }, { sound: "reaction_04", uuid: "r4" },
				],
			},
			{
				group: "Greetings", uuid: "g-greetings", mode: "random", keys: [29, 50],
				children: [
					{ sound: "hello", uuid: "h1" }, { sound: "hi there", uuid: "h2" }, { sound: "hey", uuid: "h3" },
				],
			},
			{
				group: "Music", uuid: "g-music", mode: "sequence", busyPolicy: "skipWhenPlaying",
				children: [
					{ sound: "track_01", uuid: "m1" }, { sound: "track_02", uuid: "m2" }, { sound: "track_03", uuid: "m3" },
				],
			},
		],
	},
	{ name: "Quiet", uuid: "board-quiet" },
];

//#endregion

export class MockTransport implements Transport {
	readonly isNative = false;
	readonly actions: Actions;

	/** Every call of an action, in order. */
	readonly calls: Array<{ name: keyof Actions, args: unknown[] }> = [];
	/** Every event sent, in order. */
	readonly sent: Array<{ name: keyof Events, payload: unknown }> = [];
	/** The commands that were refused, with what refused them. */
	readonly rejected: Array<{ name: string, error: unknown }> = [];
	/** What `browseSounds` answers: nothing, as a cancelled dialog, until it is changed. */
	nextBrowsedSounds: string[] = [];
	/** What `browseFolder` answers: undefined, as a cancelled dialog, until it is changed. */
	nextBrowsedFolder: string | undefined;
	/** What `checkUpdate` answers. */
	updateState: UpdaterState = "upToDate";
	/** The release the last update check found: what `updatesGetStatus` and every
	 * `updateStatusChanged` answer with, until the tests change it. */
	updateRelease: ReleaseInfoDto | null = null;
	/** The outcome of the last completed attempt: its time and its stable error, or `null`
	 * while nothing has completed. */
	updateAttempt: { at: string, error: UpdateErrorCode | null } | null = null;
	/** The version whose update bubble was dismissed. */
	dismissedUpdateVersion: string | null = null;
	/** The progress the next `updatesInstallStart` calls report, one per start: what the
	 * tests stage for the install modal to see. */
	installProgressQueue: UpdateInstallProgressDto[] = [];
	/** What the next `updatesInstallCancel` answers: `null`, as when the pipeline moved past
	 * the download, until a test stages the `cancelled` progress. */
	nextInstallCancel: UpdateInstallProgressDto | null = null;
	/** Whether the mock offers the in-app installation (`installAvailable` of the status). */
	updateInstallAvailable = false;
	/** The release URLs `openRelease` was asked for, in order. */
	readonly openedReleases: string[] = [];
	/** The directory new sounds are copied to. */
	readonly defaultMovePath = "C:\\SoundHotkeys\\Sounds";
	/** The folder of the profile the mock reports: `settings.json` and the rest of it. */
	readonly configDir = "C:\\Users\\You\\AppData\\Roaming\\SoundHotkeys";
	/** What `prepareSoundsTransfer` answers with, until it is changed: what the tests stage
	 * for the transfer modal to show. Without it, the mock counts the sounds of the folder. */
	nextTransferPrepare: SoundsTransferPrepareInfo | null = null;
	/** The progress the next transfers report, one list per transfer: what the tests stage
	 * for the modal to see. Without staging, a transfer reports preparing, one copying step
	 * and finalizing. */
	transferProgressQueue: Array<Array<Omit<SoundsTransferProgressDto, "operationId">>> = [];
	/** Asked before every command; the error it returns refuses the command. */
	refusing: ((name: string, args: unknown[]) => CommandErrorDto | undefined) | null = null;

	private sink: TransportEventSink = () => undefined;
	private readonly failures = new Map<string, CommandErrorDto[]>();
	private readonly boards: MockBoard[] = [];
	/** Every sound and group by uuid. */
	private readonly nodes = new Map<string, MockNode>();
	/** Every group and soundboard by uuid. */
	private readonly containers = new Map<string, MockContainer>();
	private currentSoundboardUuid: string | null = null;
	private settingsValue: ISettingsData;
	private readonly deviceList: AudioDeviceInfo[];
	private readonly progress = new Map<string, GroupProgressState>();
	private readonly playing = new Map<string, MockInstance>();
	private readonly durations = new Map<string, number>();
	private readonly defaultDurationMs: number;
	private readonly latestWithLog: number;
	private readonly version: string;
	private recordingSession: string | null = null;
	private hookAvailable: boolean;
	private zoomFactor = 1;
	private maximized = false;
	private tick: ReturnType<typeof setInterval> | null = null;

	constructor(private readonly options: MockTransportOptions = {}) {
		this.settingsValue = { ...defaultSettings(), ...options.settings };
		this.deviceList = clone(options.devices ?? defaultDevices());
		this.defaultDurationMs = options.defaultDurationMs ?? 4000;
		this.latestWithLog = options.latestWithLog ?? 0;
		this.version = options.version ?? "0.1.0";
		this.hookAvailable = options.hookAvailable ?? true;

		for (const spec of options.soundboards ?? demoLibrary) this.seedBoard(spec);
		const boards = this.boards;
		this.currentSoundboardUuid = options.currentSoundboardUuid
			?? boards[this.settingsValue.selectedSoundboard]?.data.uuid
			?? boards[0]?.data.uuid
			?? null;
		// As the window is made with the zoom that is saved: the zoom the settings start with is
		// the one of this window.
		this.zoomFactor = Math.min(2, Math.max(0.2, this.settingsValue.zoomFactor ?? 1));
		this.previewZoom();

		const commands = this.createCommands();
		// Every action is written down as it is called, before the command runs.
		this.actions = Object.fromEntries(actionsKeys.map(name => [
			name,
			(...args: unknown[]) => {
				this.calls.push({ name, args });
				return (commands[name] as (...commandArgs: unknown[]) => unknown)(...args);
			},
		])) as unknown as Actions;

		if (options.simulatePlayback) this.startClock();
	}

	//#region Test hooks

	/** How long the sound `uuid` lasts. */
	setDuration(uuid: string, durationMs: number): void {
		this.durations.set(uuid, durationMs);
	}

	/** Makes the next `times` calls of the command fail. */
	failNext(command: string, dto: CommandErrorDto = { code: "mock.failed", message: `Refused by the test: ${command}`, retryable: false }, times = 1): void {
		this.failures.set(command, [...(this.failures.get(command) ?? []), ...Array.from({ length: times }, () => clone(dto))]);
	}

	/** Forgets the calls and the events that were written down. */
	clearHistory(): void {
		this.calls.length = 0;
		this.sent.length = 0;
		this.rejected.length = 0;
	}

	/** The argument lists of the calls of one action. */
	callsTo(name: keyof Actions): unknown[][] {
		return this.calls.filter(call => call.name === name).map(call => call.args);
	}

	/** The payloads of the events of one name. */
	sentEvents<K extends keyof Events>(name: K): EventsMap[K][] {
		return this.sent.filter(event => event.name === name).map(event => event.payload as EventsMap[K]);
	}

	/** The id of the running recording session, which a test raises reports under. */
	recordingSessionId(): string | null {
		return this.recordingSession;
	}

	/** Says whether the keyboard hook reports the keys of the sessions started from now on. */
	setHookAvailable(available: boolean): void {
		this.hookAvailable = available;
	}

	/** Simulates the keys pressed so far in the running recording session, as the keyboard
	 * hook reports them while it runs. */
	pressKeys(combination: number[]): void {
		if (this.recordingSession === null) return;
		this.emit("keyRecordingProgress", {
			uuid: this.recordingSession, combination, completed: false, cancelled: false,
		});
	}

	/** Simulates every key of the recording coming back up: as with the hook, the session ends
	 * by itself with what was pressed. */
	releaseKeys(combination: number[]): void {
		const uuid = this.recordingSession;
		if (uuid === null) return;
		this.recordingSession = null;
		this.emit("keyRecordingProgress", { uuid, combination, completed: true, cancelled: false });
	}

	/** Simulates an Escape going down under the session: as with the hook, the session is given
	 * up at once, keeping nothing. */
	escapeKeys(): void {
		this.giveUpSession();
	}

	/** The running session, if there is one, reports itself as given up and is over: what an
	 * Escape, a stop, or a session that starts over it does, as with the backend. */
	private giveUpSession(): void {
		const uuid = this.recordingSession;
		if (uuid === null) return;
		this.recordingSession = null;
		this.emit("keyRecordingProgress", { uuid, combination: [], completed: false, cancelled: true });
	}

	/** The settings as they are saved. */
	savedSettings(): ISettingsData {
		return clone(this.settingsValue);
	}

	/** The output devices the backend lists from now on: a device plugged in or unplugged. What
	 * the window cached before is not changed by it. */
	setDevices(devices: AudioDeviceInfo[]): void {
		this.deviceList.splice(0, this.deviceList.length, ...clone(devices));
	}

	//#endregion

	//#region The folders and the transfer of the sounds

	/** The folder the sounds are in now: what the settings name, or the standard one. */
	currentSoundsDir(): string {
		return this.settingsValue.soundsLocation || this.defaultMovePath;
	}

	/** A folder as the paths of the sounds are told apart by: the separators of Windows, and
	 * no mind for the case of the letters, the way the backend reads a path. */
	private dirKey(dir: string): string {
		return dir.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
	}

	/** The sounds of the library whose file is inside the folder. */
	private soundsInside(dir: string): MockNode[] {
		const key = `${this.dirKey(dir)}\\`;
		return [...this.nodes.values()].filter(node => !isGroup(node)
			&& this.dirKey((node.data as ISoundData).path).startsWith(key));
	}

	/** The target of a transfer: the folder picked, or the standard one for a reset. */
	private transferTarget(path: string | null): string {
		const picked = path?.trim();
		return picked ? picked : this.defaultMovePath;
	}

	/** What a completed transfer leaves the library as: the sounds inside the old folder carry
	 * the new one in the place of it, and the settings name it — nothing for the standard one.
	 * The window is told of the settings, as the backend does. */
	private applySoundsTransfer(path: string | null): void {
		const old = this.currentSoundsDir();
		const target = this.transferTarget(path);
		const oldKey = this.dirKey(old);
		const join = target.endsWith("\\") ? "" : "\\";
		for (const node of this.nodes.values()) {
			if (isGroup(node)) continue;
			const data = node.data as ISoundData;
			if (!this.dirKey(data.path).startsWith(`${oldKey}\\`)) continue;
			// The letters were only read, not rewritten: what followed the old folder keeps its
			// own case.
			data.path = `${target}${join}${data.path.slice(oldKey.length + 1)}`;
		}
		this.settingsValue.soundsLocation = path?.trim() ?? "";
		this.emit("settingsChanged", clone(this.settingsValue));
	}

	//#endregion

	//#region Seeding

	private seedBoard(spec: MockSeedSoundboard): void {
		const board: MockBoard = {
			data: {
				uuid: spec.uuid ?? newId(), name: spec.name, volume: spec.volume ?? 1, keys: spec.keys ?? [],
				linkedFolder: spec.linkedFolder ?? null, hasSounds: false, isGroup: false,
			},
			children: [],
		};
		this.boards.push(board);
		this.containers.set(board.data.uuid, board);
		for (const child of spec.children ?? []) board.children.push(this.seedNode(child, board));
		board.data.hasSounds = board.children.length > 0;
	}

	private seedNode(spec: MockSeedNode, parent: MockContainer): MockNode {
		const node: MockNode = "sound" in spec
			? {
				data: {
					uuid: spec.uuid ?? newId(), name: spec.sound, volume: spec.volume ?? 1, keys: spec.keys ?? [],
					path: spec.path ?? `${this.defaultMovePath}\\${spec.sound}.mp3`, isGroup: false,
				},
				children: [],
				parent,
			}
			: {
				data: {
					uuid: spec.uuid ?? newId(), name: spec.group, volume: spec.volume ?? 1, keys: spec.keys ?? [],
					mode: spec.mode ?? "shuffle", busyPolicy: spec.busyPolicy ?? "app", isGroup: true,
				},
				children: [],
				parent,
			};
		this.nodes.set(node.data.uuid, node);
		if ("group" in spec) {
			this.containers.set(node.data.uuid, node);
			for (const child of spec.children) node.children.push(this.seedNode(child, node));
			const uuids = node.children.map(child => child.data.uuid);
			const played = (spec.played ?? []).filter(uuid => uuids.includes(uuid));
			this.progress.set(node.data.uuid, {
				sequenceIndex: uuids.indexOf(played[played.length - 1] ?? ""),
				played,
				order: uuids.filter(uuid => !played.includes(uuid)),
			});
		}
		return node;
	}

	//#endregion

	//#region Transport

	async start(sink: TransportEventSink): Promise<void> {
		this.sink = sink;
	}

	async stop(): Promise<void> {
		this.stopClock();
	}

	/** The snapshot a (re)created window hydrates from. What plays goes on playing while no
	 * window exists, so a window created later finds it here. */
	async getInitialContent(): Promise<IInitialContent> {
		this.check("getInitialContent");
		const board = this.currentBoard();
		return {
			settings: clone(this.settingsValue),
			soundboards: this.boards.map(item => clone(item.data)),
			initialPlayables: board ? this.containerItems(board) : [],
			currentSoundboardUuid: board?.data.uuid ?? null,
			shouldShowChangelog: this.settingsValue.latestLogViewed < this.latestWithLog,
			audioDevices: clone(this.deviceList),
			playingInstances: [...this.playing.values()].map(instance => ({
				uuid: instance.leaf.data.uuid, instanceId: instance.instanceId,
			})),
		};
	}

	/** The dictionary of the saved language, as the backend builds it: English with the
	 * language over it. */
	async getLocalization(): Promise<LocalizationSnapshot> {
		this.check("getLocalization");
		const locale = this.settingsValue.locale;
		return {
			requestedLocale: locale,
			locale,
			languages: [
				{ locale: "en", name: englishCatalog.name },
				{ locale: "ru", name: russianCatalog.name },
			],
			messages: locale === "ru"
				? { ...englishCatalog.messages, ...russianCatalog.messages }
				: { ...englishCatalog.messages },
			diagnostics: [],
		};
	}

	private emit<K extends keyof Events>(name: K, payload: EventsMap[K]): void {
		this.sent.push({ name, payload: clone(payload) });
		this.sink(name, payload);
	}

	//#endregion

	//#region Refusals

	private notFound(what: string): CommandErrorDto {
		return { code: "library.notFound", message: `${what} is not found`, retryable: false };
	}

	/** Refuses the command when a test asked for it. Throws what Tauri rejects with. */
	private check(name: string, args: unknown[] = []): void {
		const queued = this.failures.get(name);
		if (queued?.length) throw queued.shift();
		const refusal = this.refusing?.(name, args);
		if (refusal) throw refusal;
	}

		/** A command that returns nothing and whose refusal the caller handles: it is written down
	 * as `fire` does, and then rejected with. */
	private reported(name: string, args: unknown[], run: () => void): Promise<void> {
		try {
			this.check(name, args);
			run();
		} catch (error) {
			this.rejected.push({ name, error });
			console.warn(`The mock backend refused ${name}.`, error);
			return Promise.reject(error);
		}
		return Promise.resolve();
	}

	/** A command that returns nothing. As on Tauri, a refusal does not reach the caller. */
	private fire(name: string, args: unknown[], run: () => void): void {
		try {
			this.check(name, args);
			run();
		} catch (error) {
			this.rejected.push({ name, error });
			console.warn(`The mock backend refused ${name}.`, error);
		}
	}

	//#endregion

	//#region The library

	private nodeOf(uuid: string): MockNode | undefined {
		return this.nodes.get(uuid);
	}

	private containerOf(uuid: string): MockContainer | undefined {
		return this.containers.get(uuid);
	}

	private groupOf(uuid: string): GroupNode | undefined {
		const node = this.nodeOf(uuid);
		return node && isGroup(node) ? node : undefined;
	}

	private currentBoard(): MockBoard | undefined {
		return this.boards.find(board => board.data.uuid === this.currentSoundboardUuid);
	}

	private currentIndex(): number {
		const index = this.boards.indexOf(this.currentBoard() as MockBoard);
		return index < 0 ? 0 : index;
	}

	private boardOf(node: MockNode): MockBoard | null {
		let parent: MockContainer | null = node.parent;
		while (parent && !isBoard(parent)) parent = parent.parent;
		return parent;
	}

	private inLinkedSoundboard(node: MockNode): boolean {
		return this.boardOf(node)?.data.linkedFolder != null;
	}

	/** A soundboard with data set before anyone hears of it. */
	private createBoard(name: string, uuid: string = newId()): MockBoard {
		const board: MockBoard = {
			data: {
				uuid, name, volume: 1, keys: [], linkedFolder: null, hasSounds: false, isGroup: false,
			},
			children: [],
		};
		this.boards.push(board);
		this.containers.set(board.data.uuid, board);
		return board;
	}

	private announceBoard(board: MockBoard, isCurrent = false): void {
		this.emit("soundboardAdded", {
			soundboard: clone(board.data), index: this.boards.indexOf(board), isCurrent,
		});
	}

	private createNode(data: NodeData, parent: MockContainer | null): MockNode {
		const node: MockNode = { data: clone(data), children: [], parent };
		this.nodes.set(node.data.uuid, node);
		if (isGroup(node)) this.containers.set(node.data.uuid, node);
		return node;
	}

	private detach(node: MockNode): void {
		const parent = node.parent;
		if (!parent) return;
		const index = parent.children.indexOf(node);
		if (index >= 0) parent.children.splice(index, 1);
		node.parent = null;
	}

	private forget(node: MockNode): void {
		for (const child of node.children) this.forget(child);
		this.nodes.delete(node.data.uuid);
		this.containers.delete(node.data.uuid);
		this.progress.delete(node.data.uuid);
	}

	/** A copy of a subtree with uuids of its own, as the backend copies a playable. */
	private copyOf(node: MockNode, parent: MockContainer | null): MockNode {
		const copy = this.createNode({ ...clone(node.data), uuid: newId() }, parent);
		copy.children = node.children.map(child => this.copyOf(child, copy));
		if (isGroup(copy)) this.progress.set(copy.data.uuid, { sequenceIndex: -1, played: [], order: [] });
		return copy;
	}

	/** What the UI receives for a node: its data, with the progress for a group. */
	private dataOf(node: MockNode): NodeData {
		return isGroup(node) ? { ...clone(node.data), progress: this.viewOf(node) } : clone(node.data);
	}

	private containerItems(container: MockContainer): IPlayableArgs[] {
		return container.children.map(node => ({
			data: this.dataOf(node),
			isPlaying: this.isPlaying(node),
			isInLinkedSoundboard: this.inLinkedSoundboard(node),
		}));
	}

	private nameTree(node: MockNode): INameNode {
		return {
			uuid: node.data.uuid, name: node.data.name, isGroup: isGroup(node),
			children: node.children.map(child => this.nameTree(child)),
		};
	}

	/** Puts nodes in a container and tells the UI, one event per node as the backend does.
	 * Without an index the nodes are appended. */
	private insertNodes(parent: MockContainer, nodes: MockNode[], index?: number): void {
		let position = index === undefined ? parent.children.length : Math.max(0, Math.min(index, parent.children.length));
		for (const node of nodes) {
			parent.children.splice(position, 0, node);
			node.parent = parent;
			this.emit("playablesAdded", {
				parentUuid: parent.data.uuid,
				playables: [{ playable: this.dataOf(node), isPlaying: this.isPlaying(node) }],
				index: position,
			});
			position += 1;
		}
		this.captureProgress(parent);
	}

	/** Reports the progress of a container when it is a group. */
	private captureProgress(container: MockContainer | null): void {
		const group = container ? this.groupOf(container.data.uuid) : undefined;
		if (group) this.emit("groupProgressChanged", this.viewOf(group));
	}

	//#endregion

	//#region Playback

	private startClock(): void {
		if (this.tick !== null) return;
		const tickMs = this.options.tickMs ?? 100;
		this.tick = setInterval(() => this.advance(tickMs), tickMs);
		// The clock must not be what keeps a finished test run alive.
		(this.tick as unknown as { unref?: () => void }).unref?.();
	}

	private stopClock(): void {
		if (this.tick !== null) clearInterval(this.tick);
		this.tick = null;
	}

	/** Moves the clock of the copies forward: where they are is reported, and a copy that
	 * reached its end ends. */
	advance(ms: number): void {
		const loops = actionState(this.settingsValue, "toggleSoundLooping");
		for (const instance of [...this.playing.values()]) {
			instance.positionMs += ms;
			if (instance.positionMs >= instance.durationMs) {
				if (loops) instance.positionMs %= instance.durationMs;
				else {
					this.finishInstance(instance);
					continue;
				}
			}
			this.reportProgress(instance);
		}
	}

	/** Ends a copy, as the audio engine reports a copy that is over. */
	endInstance(instanceId: string): void {
		const instance = this.playing.get(instanceId);
		if (instance) this.finishInstance(instance);
	}

	/** The copies that play, by instance id. */
	playingInstanceIds(): string[] {
		return [...this.playing.keys()];
	}

	private report(event: PlaybackEvent): void {
		this.emit("playbackEvent", event);
	}

	private reportProgress(instance: MockInstance): void {
		this.report({
			progress: {
				instanceId: instance.instanceId,
				positionMs: Math.round(instance.positionMs),
				durationMs: instance.durationMs,
			},
		});
	}

	private finishInstance(instance: MockInstance): void {
		this.playing.delete(instance.instanceId);
		this.report({ ended: { instanceId: instance.instanceId } });
		this.emit("notPlaying", this.hierarchyOf(instance.leaf));
		// The backend says so once the last copy of a playable is gone.
		if (![...this.playing.values()].some(other => other.leaf === instance.leaf)) {
			this.emit("stop", instance.leaf.data.uuid);
		}
	}

	private durationOf(leaf: MockNode): number {
		return this.durations.get(leaf.data.uuid) ?? this.defaultDurationMs;
	}

	/** Uuids from the soundboard down to the node. */
	private hierarchyOf(node: MockNode): string[] {
		const uuids = [node.data.uuid];
		for (let parent = node.parent; parent !== null; parent = "parent" in parent ? parent.parent : null) {
			uuids.unshift(parent.data.uuid);
		}
		return uuids;
	}

	private effectiveVolume(node: MockNode): number {
		let volume = node.data.volume;
		for (let parent = node.parent; parent !== null; parent = "parent" in parent ? parent.parent : null) {
			volume *= parent.data.volume;
		}
		return volume;
	}

	private isPlaying(node: MockNode): boolean {
		return [...this.playing.values()].some(instance => this.hierarchyOf(instance.leaf).includes(node.data.uuid));
	}

	private progressOf(group: GroupNode): GroupProgressState {
		let state = this.progress.get(group.data.uuid);
		if (!state) {
			state = { sequenceIndex: -1, played: [], order: [] };
			this.progress.set(group.data.uuid, state);
		}
		return state;
	}

	private viewOf(group: GroupNode): IGroupProgressView {
		const state = this.progressOf(group);
		const present = group.children.map(child => child.data.uuid);
		const played = state.played.filter(uuid => present.includes(uuid));
		return {
			groupUuid: group.data.uuid,
			playedCount: group.data.mode === "sequence" ? state.sequenceIndex + 1
				: group.data.mode === "shuffle" ? played.length : 0,
			totalCount: group.children.length,
			playedChildUuids: group.data.mode === "shuffle" ? played : [],
		};
	}

	/** What the groups remember, to give it back when a launch is refused. */
	private snapshotProgress(): Map<string, GroupProgressState> {
		return new Map([...this.progress].map(([uuid, state]) =>
			[uuid, { ...state, played: [...state.played], order: [...state.order] }]));
	}

	/** Decides what a launch of `node` plays. A sound plays itself; a group picks by its mode
	 * and goes on inside what it picked. Returns false when nothing can play; `choosers` gets
	 * the groups that picked, the outer one first. */
	private choose(node: MockNode, leaves: MockNode[], choosers: GroupNode[]): boolean {
		if (!isGroup(node)) {
			leaves.push(node);
			return true;
		}
		const children = node.children;
		if (children.length === 0) return false;

		const state = this.progressOf(node);
		let picks: MockNode[];
		switch (node.data.mode) {
			case "first":
				picks = [children[0]!];
				break;
			case "random":
				picks = [children[Math.floor(Math.random() * children.length)]!];
				break;
			case "sequence":
				state.sequenceIndex = (state.sequenceIndex + 1) % children.length;
				picks = [children[state.sequenceIndex]!];
				break;
				case "shuffle": {
					// What is left of the cycle among the children that are still there.
					state.order = state.order.filter(uuid => children.some(child => child.data.uuid === uuid));
					if (state.order.length === 0) {
						const last = state.played.at(-1);
						const cycle = shuffle(children.map(child => child.data.uuid));
						// A new cycle does not start with the sound that ended the last one.
						const other = cycle.findIndex(uuid => uuid !== last);
						if (other > 0) [cycle[0], cycle[other]] = [cycle[other]!, cycle[0]!];
						state.played = [];
						state.order = cycle;
					}
				const next = state.order.shift()!;
				state.played.push(next);
				picks = [children.find(child => child.data.uuid === next)!];
				break;
			}
			case "combine":
				picks = [...children];
				break;
			default:
				return false;
		}
		choosers.push(node);
		let any = false;
		for (const pick of picks) {
			if (this.choose(pick, leaves, choosers)) any = true;
		}
		return any;
	}

	private launch(leaves: MockNode[], softError: boolean): void {
		const settings = this.settingsValue;
		const sounds: Audio[] = leaves.map(leaf => ({
			uuid: leaf.data.uuid,
			instanceId: newId(),
			path: (leaf.data as ISoundData).path,
			volume: this.effectiveVolume(leaf),
		}));
		const devices = [
			{ id: settings.mainDevice, volume: settings.mainDeviceVolume },
			...(settings.secondaryDevice ? [{ id: settings.secondaryDevice, volume: settings.secondaryDeviceVolume }] : []),
		];
		// As the backend tells it: the launch, then what plays, then where each copy is.
		this.emit("play", { data: { sounds, devices, loops: actionState(settings, "toggleSoundLooping") }, softError });
		this.emit("playing", [...new Set(leaves.flatMap(leaf => this.hierarchyOf(leaf)))]);
		for (const [index, leaf] of leaves.entries()) {
			const instance: MockInstance = {
				instanceId: sounds[index]!.instanceId, leaf, positionMs: 0, durationMs: this.durationOf(leaf),
			};
			this.playing.set(instance.instanceId, instance);
			this.report({ started: { instanceId: instance.instanceId } });
			this.reportProgress(instance);
		}
	}

	/** Stops every copy that plays inside the playable, or is the playable. */
	private stopUuid(uuid: string): void {
		for (const instance of [...this.playing.values()]) {
			if (this.hierarchyOf(instance.leaf).includes(uuid)) this.finishInstance(instance);
		}
	}

	private setZoom(value: number): void {
		this.zoomFactor = Math.min(2, Math.max(0.2, value));
		this.previewZoom();
		this.emit("zoomFactorChanged", this.zoomFactor);
	}

	/** A browser preview of what the webview does. */
	private previewZoom(): void {
		if (typeof document !== "undefined" && "zoom" in document.documentElement.style) {
			document.documentElement.style.zoom = String(this.zoomFactor);
		}
	}

	//#endregion

	//#region Commands

	private createCommands(): Actions {
		return {
			minimize: () => undefined,
			toggleMaximizedState: () => {
				this.maximized = !this.maximized;
				this.emit("windowStateChanged", this.maximized ? "maximized" : "restored");
			},
			close: () => undefined,
			startWindowDrag: () => undefined,
			zoomIncrement: value => this.setZoom(this.zoomFactor + value),
			zoomSet: value => this.setZoom(value),
			zoomGet: async () => this.zoomFactor,
			zoomReset: () => this.setZoom(1),

			addSounds: async (sounds, destinationId, _moveFile, startIndex, _operationId) => {
				this.check("addSounds", [sounds, destinationId, startIndex]);
				// Without a destination the sounds open a soundboard of their own.
				const parent = destinationId === null
					? this.createBoard("New Soundboard")
					: this.containerOf(destinationId) ?? null;
				if (!parent) throw this.notFound(`Container ${destinationId}`);
				// The soundboard is announced before what it holds.
				if (destinationId === null) this.announceBoard(parent as MockBoard);
				this.insertNodes(parent, sounds.map(sound => this.createNode(sound, parent)), startIndex);
				if (isBoard(parent)) parent.data.hasSounds = parent.children.length > 0;
				return { status: "saved", containerUuid: parent.data.uuid };
			},
			saveSoundboards: async () => {
				this.check("saveSoundboards");
			},
			getUnfinishedImports: async () => {
				this.check("getUnfinishedImports");
				return [];
			},
			cancelUnfinishedImport: async operationId => {
				this.check("cancelUnfinishedImport", [operationId]);
			},
			editPlayable: data => this.reported("editPlayable", [data], () => {
				const node = this.nodeOf(data.uuid);
				if (!node) throw this.notFound(`Playable ${data.uuid}`);
				const modeBefore = isGroup(node) ? node.data.mode : null;
				const { isGroup: _isGroup, ...fields } = clone(data) as NodeData;
				void _isGroup;
				node.data = { ...node.data, ...fields } as NodeData;
				if (isGroup(node)) {
					// Only a mode change clears the progress; a rename or a volume change keeps it.
					if (node.data.mode !== modeBefore) this.progress.set(node.data.uuid, { sequenceIndex: -1, played: [], order: [] });
					this.captureProgress(node);
				}
				this.emit("playableChanged", this.dataOf(node));
			}),
			copyOrMovePlayable: (uuid, destinationId, move, destinationIndex) => this.reported("copyOrMovePlayable", [uuid, destinationId, move, destinationIndex], () => {
				const node = this.nodeOf(uuid);
				if (!node) throw this.notFound(`Playable ${uuid}`);
				const source = node.parent;

				if (destinationId === null) {
					// Dropped on the list of soundboards: it becomes a soundboard of its own.
					if (!source) return;
					this.detach(node);
					this.emit("playableRemoved", clone(node.data));
					const board = this.createBoard(node.data.name);
					this.insertNodes(board, [node], 0);
					board.data.hasSounds = true;
					this.announceBoard(board);
					return;
				}
				const destination = this.containerOf(destinationId);
				if (!destination) throw this.notFound(`Container ${destinationId}`);
				let inserted = node;
				if (move) {
					// The source goes first, so what comes after it shifts down.
					this.detach(node);
					this.emit("playableRemoved", clone(node.data));
				} else {
					inserted = this.copyOf(node, destination);
				}
				this.insertNodes(destination, [inserted], destinationIndex);
				if (move) this.captureProgress(source);
			}),
			deletePlayable: uuid => this.reported("deletePlayable", [uuid], () => {
				const node = this.nodeOf(uuid);
				if (!node) throw this.notFound(`Playable ${uuid}`);
				this.stopUuid(uuid);
				const parent = node.parent;
				const board = this.boardOf(node);
				this.detach(node);
				this.forget(node);
				this.captureProgress(parent);
				if (board) board.data.hasSounds = board.children.length > 0;
				this.emit("playableRemoved", clone(node.data));
			}),
			getSoundDataFromPaths: async paths => {
				this.check("getSoundDataFromPaths", [paths]);
				return paths.map(path => ({
					uuid: newId(), name: fileName(path).replace(/\.[^.]*$/, ""), volume: 1, keys: [], path, isGroup: false,
				}));
			},
			getValidSoundPaths: async paths => {
				this.check("getValidSoundPaths", [paths]);
				return paths.filter(path => validSoundExts.includes(extension(path)));
			},
			getPlayableRoot: async uuid => {
				this.check("getPlayableRoot", [uuid]);
				const node = this.nodeOf(uuid);
				const board = node ? this.boardOf(node) : this.boards.find(item => item.data.uuid === uuid);
				return board ? clone(board.data) : undefined;
			},
			getPlayable: async uuid => {
				this.check("getPlayable", [uuid]);
				const node = this.nodeOf(uuid);
				if (!node) return undefined;
				return {
					data: this.dataOf(node),
					isPlaying: this.isPlaying(node),
					isInLinkedSoundboard: this.inLinkedSoundboard(node),
				};
			},
			getContainerItems: async uuid => {
				this.check("getContainerItems", [uuid]);
				const container = this.containerOf(uuid);
				return container ? this.containerItems(container) : [];
			},
			getContainerNames: async uuid => {
				this.check("getContainerNames", [uuid]);
				const container = this.containerOf(uuid);
				return container ? container.children.map(node => this.nameTree(node)) : [];
			},
			createGroup: (mainUuid, secondUuid, copy) => this.reported("createGroup", [mainUuid, secondUuid, copy], () => {
				const main = this.nodeOf(mainUuid);
				const second = this.nodeOf(secondUuid);
				if (!main) throw this.notFound(`Playable ${mainUuid}`);
				if (!second) throw this.notFound(`Playable ${secondUuid}`);
				const parent = main.parent;
				if (!parent) return;
				const index = Math.max(0, parent.children.indexOf(main));

				// The second sound leaves its place unless it is copied; then the main one does.
				if (!copy) {
					this.detach(second);
					this.emit("playableRemoved", clone(second.data));
				}
				this.detach(main);
				this.emit("playableRemoved", clone(main.data));

				// The group takes the name and the place of the main sound.
				const group = this.createNode({
					uuid: newId(), name: main.data.name, volume: 1, keys: [], isGroup: true,
					mode: "sequence", busyPolicy: "app",
				}, parent);
				this.progress.set(group.data.uuid, { sequenceIndex: -1, played: [], order: [] });
				main.parent = group;
				group.children.push(main);
				const partner = copy ? this.copyOf(second, group) : second;
				if (!copy) partner.parent = group;
				group.children.push(partner);
				parent.children.splice(index, 0, group);
				this.emit("playablesAdded", {
					parentUuid: parent.data.uuid, playables: [{ playable: this.dataOf(group), isPlaying: false }], index,
				});
			}),
			ungroupGroup: groupUuid => this.reported("ungroupGroup", [groupUuid], () => {
				const node = this.groupOf(groupUuid);
				if (!node) throw this.notFound(`Group ${groupUuid}`);
				const parent = node.parent;
				if (!parent) return;
				const children = [...node.children];
				const index = Math.max(0, parent.children.indexOf(node));
				this.detach(node);
				this.emit("playableRemoved", clone(node.data));
				// The children keep their order and take the place of the group, one event each.
				let position = index;
				for (const child of children) {
					parent.children.splice(position, 0, child);
					child.parent = parent;
					this.emit("playablesAdded", {
						parentUuid: parent.data.uuid,
						playables: [{ playable: this.dataOf(child), isPlaying: this.isPlaying(child) }],
						index: position,
					});
					position += 1;
				}
				this.nodes.delete(node.data.uuid);
				this.containers.delete(node.data.uuid);
				this.progress.delete(node.data.uuid);
				this.captureProgress(parent);
			}),
			createEmptyGroup: async (soundboardUuid, name, mode = "shuffle") => {
				this.check("createEmptyGroup", [soundboardUuid, name, mode]);
				const board = this.containerOf(soundboardUuid);
				if (!board) throw this.notFound(`Soundboard ${soundboardUuid}`);
				const group = this.createNode({
					uuid: newId(), name, volume: 1, keys: [], isGroup: true, mode, busyPolicy: "app",
				}, board);
				this.progress.set(group.data.uuid, { sequenceIndex: -1, played: [], order: [] });
				const index = board.children.length;
				board.children.push(group);
				// A group that was just created opens expanded.
				this.emit("playablesAdded", {
					parentUuid: board.data.uuid, playables: [{ playable: this.dataOf(group), isPlaying: false }],
					index, initialExpanded: true,
				});
				return this.dataOf(group) as IGroupData;
			},
			resetGroupProgress: async groupUuid => {
				this.check("resetGroupProgress", [groupUuid]);
				const group = this.groupOf(groupUuid);
				if (!group) throw this.notFound(`Group ${groupUuid}`);
				this.progress.set(groupUuid, { sequenceIndex: -1, played: [], order: [] });
				this.emit("groupProgressChanged", this.viewOf(group));
			},

			getSoundboard: async uuid => {
				this.check("getSoundboard", [uuid]);
				const board = this.boards.find(item => item.data.uuid === uuid);
				if (!board) throw this.notFound(`Soundboard ${uuid}`);
				return { soundboard: clone(board.data), isAlone: this.boards.length === 1 };
			},
			getNewSoundboard: async () => {
				this.check("getNewSoundboard");
				return {
					uuid: newId(), name: "", volume: 1, keys: [], linkedFolder: null, hasSounds: false, isGroup: false,
				};
			},
			addSoundboard: soundboard => this.reported("addSoundboard", [soundboard], () => {
				const board = this.createBoard(soundboard.name, soundboard.uuid);
				board.data = { ...clone(soundboard), linkedFolder: soundboard.linkedFolder ?? null, hasSounds: false };
				this.announceBoard(board);
			}),
			moveSoundboard: (uuid, destinationIndex) => this.reported("moveSoundboard", [uuid, destinationIndex], () => {
				const index = this.boards.findIndex(board => board.data.uuid === uuid);
				if (index < 0) throw this.notFound(`Soundboard ${uuid}`);
				const isCurrent = uuid === this.currentSoundboardUuid;
				const [board] = this.boards.splice(index, 1);
				const target = Math.max(0, Math.min(destinationIndex, this.boards.length));
				this.boards.splice(target, 0, board!);
				this.emit("soundboardRemoved", clone(board!.data));
				this.emit("soundboardAdded", { soundboard: clone(board!.data), isCurrent, index: target });
				this.settingsValue.selectedSoundboard = this.currentIndex();
			}),
			deleteSoundboard: uuid => this.reported("deleteSoundboard", [uuid], () => {
				const index = this.boards.findIndex(board => board.data.uuid === uuid);
				if (index < 0) throw this.notFound(`Soundboard ${uuid}`);
				const [board] = this.boards.splice(index, 1);
				for (const child of board!.children) this.forget(child);
				this.stopUuid(uuid);
				this.emit("soundboardRemoved", clone(board!.data));
				this.containers.delete(uuid);
				if (this.currentSoundboardUuid === uuid) {
					const next = this.boards[Math.max(0, Math.min(index, this.boards.length - 1))];
					this.currentSoundboardUuid = next?.data.uuid ?? null;
					if (next) this.emit("currentSoundboardChanged", clone(next.data));
				}
				this.settingsValue.selectedSoundboard = this.currentIndex();
			}),
			editSoundboard: soundboard => this.reported("editSoundboard", [soundboard], () => {
				const board = this.boards.find(item => item.data.uuid === soundboard.uuid);
				if (!board) throw this.notFound(`Soundboard ${soundboard.uuid}`);
				board.data = { ...clone(soundboard), hasSounds: board.children.length > 0 };
				this.emit("soundboardChanged", clone(board.data));
				if (board.data.uuid === this.currentSoundboardUuid) this.emit("currentSoundboardChanged", clone(board.data));
			}),
			setCurrentSoundboard: uuid => this.fire("setCurrentSoundboard", [uuid], () => {
				const board = this.boards.find(item => item.data.uuid === uuid);
				if (!board) throw this.notFound(`Soundboard ${uuid}`);
				if (board.data.uuid === this.currentSoundboardUuid) return;
				this.currentSoundboardUuid = board.data.uuid;
				this.settingsValue.selectedSoundboard = this.currentIndex();
				this.emit("currentSoundboardChanged", clone(board.data));
			}),
			getCurrentSoundboard: async () => {
				this.check("getCurrentSoundboard");
				const board = this.currentBoard();
				return board ? clone(board.data) : undefined;
			},
			getSoundboards: async () => {
				this.check("getSoundboards");
				return this.boards.map(board => clone(board.data));
			},
			getInitialSoundboardIndex: async () => {
				this.check("getInitialSoundboardIndex");
				return this.currentIndex();
			},
			sortSoundboard: async uuid => {
				this.check("sortSoundboard", [uuid]);
				const container = this.containerOf(uuid);
				if (!container) throw this.notFound(`Container ${uuid}`);
				container.children.sort((a, b) => a.data.name.localeCompare(b.data.name));
				this.emit("containerSorted", {
					containerUuid: uuid, itemsUuids: container.children.map(node => node.data.uuid),
				});
				this.captureProgress(container);
			},

			flagChangelogViewed: () => this.fire("flagChangelogViewed", [], () => {
				this.settingsValue.latestLogViewed = this.latestWithLog;
			}),
			installUpdate: () => undefined,
			quitApp: () => this.fire("quitApp", [], () => undefined),
			checkUpdate: async () => {
				this.check("checkUpdate");
				return this.updateState;
			},

			setMainDevice: (id, volume) => this.fire("setMainDevice", [id, volume], () => {
				if (id !== undefined) this.settingsValue.mainDevice = id;
				if (volume !== undefined) this.settingsValue.mainDeviceVolume = volume;
				this.emit("settingsChanged", clone(this.settingsValue));
			}),
			setSecondaryDevice: (id, volume) => this.fire("setSecondaryDevice", [id, volume], () => {
				if (id !== undefined) this.settingsValue.secondaryDevice = id;
				if (volume !== undefined) this.settingsValue.secondaryDeviceVolume = volume;
				this.emit("settingsChanged", clone(this.settingsValue));
			}),
			getAudioDevices: async () => {
				this.check("getAudioDevices");
				return clone(this.deviceList);
			},
			setDeviceVolumeLive: (_device, _volume) => undefined,
			getSettings: async () => {
				this.check("getSettings");
				return clone(this.settingsValue);
			},
			saveSettings: async settings => {
				this.check("saveSettings", [settings]);
				for (const [key, value] of Object.entries(settings)) {
					if (value !== undefined) {
						(this.settingsValue as unknown as Record<string, unknown>)[key] = clone(value);
					}
				}
				// Told once the settings are written, as the backend does.
				this.emit("settingsChanged", clone(this.settingsValue));
			},
			shouldShowChangelog: async () => {
				this.check("shouldShowChangelog");
				return this.settingsValue.latestLogViewed < this.latestWithLog;
			},
			executeQuickAction: async name => {
				this.check("executeQuickAction", [name]);
				const settings = this.settingsValue;
				switch (name) {
					case "stopSounds":
						for (const instance of [...this.playing.values()]) this.finishInstance(instance);
						break;
					case "playRandomSound": {
						const board = this.currentBoard();
						const candidates = board?.children ?? [];
						if (candidates.length === 0) break;
						this.launchUuid(candidates[Math.floor(Math.random() * candidates.length)]!.data.uuid, true);
						break;
					}
					case "toggleKeybinds":
						settings.quickActionStates.toggleKeybinds = !actionState(settings, name);
						this.emit("keybindsStateChanged", actionState(settings, name));
						break;
					case "toggleSoundOverlap":
						settings.quickActionStates.toggleSoundOverlap = !actionState(settings, name);
						this.emit("overlapSoundsStateChanged", actionState(settings, name));
						break;
					case "toggleSoundLooping":
						settings.quickActionStates.toggleSoundLooping = !actionState(settings, name);
						this.emit("loopSoundsChanged", actionState(settings, name));
						break;
				}
			},

			openRepo: () => undefined,
			openFeedback: () => undefined,

			browseSounds: async () => {
				this.check("browseSounds");
				return [...this.nextBrowsedSounds];
			},
			browseFolder: async () => {
				this.check("browseFolder");
				return this.nextBrowsedFolder;
			},
			getNameFromPath: async path => {
				this.check("getNameFromPath", [path]);
				return fileName(path).replace(/\.[^.]*$/, "");
			},
			getDefaultMovePath: async () => {
				this.check("getDefaultMovePath");
				return this.defaultMovePath;
			},
			parsePath: async path => {
				this.check("parsePath", [path]);
				const normalized = path.replace(/\//g, "\\");
				const separator = normalized.lastIndexOf("\\");
				// A bare file name is not a location.
				return separator <= 0 ? null : normalized;
			},
			revealInExplorer: async () => {},

			startKeyRecordingSession: async () => {
				this.check("startKeyRecordingSession");
				// One session at a time, as with the backend: the one that ran is given up.
				this.giveUpSession();
				this.recordingSession = newId();
				return { sessionId: this.recordingSession, hookAvailable: this.hookAvailable };
			},
			stopKeyRecordingSession: sessionId => this.fire("stopKeyRecordingSession", [sessionId], () => {
				if (this.recordingSession === sessionId) this.giveUpSession();
			}),
			setTextInputActive: () => undefined,

			getNewsHtml: async () => {
				this.check("getNewsHtml");
				return newsHtml;
			},
			getVersion: async () => {
				this.check("getVersion");
				return this.version;
			},
			// The handover is waited for by the shell, which the mock does not stand in for.
			flushCompleted: () => undefined,

			play: uuid => this.fire("play", [uuid], () => {
				this.launchUuid(uuid, false);
			}),
			stop: uuid => this.fire("stop", [uuid], () => this.stopUuid(uuid)),
			stopAll: () => this.fire("stopAll", [], () => {
				for (const instance of [...this.playing.values()]) this.finishInstance(instance);
			}),
			seek: (instanceId, positionMs) => this.fire("seek", [instanceId, positionMs], () => {
				const instance = this.playing.get(instanceId);
				if (!instance) return;
				// As with an audio element, the position stays inside the sound.
				instance.positionMs = Math.max(0, Math.min(positionMs, instance.durationMs));
				this.reportProgress(instance);
			}),

			updatesGetStatus: async () => {
				this.check("updatesGetStatus");
				return clone(this.updateStatus());
			},
			updatesCheckNow: async () => {
				this.check("updatesCheckNow");
				// A completed attempt of now: the times move, the release stays as
				// it is staged, and every listener hears of it.
				const at = new Date().toISOString();
				this.updateAttempt = { at, error: null };
				const status = this.updateStatus();
				this.emit("updateStatusChanged", clone(status));
				return clone(status);
			},
			updatesSetSchedule: async change => {
				this.check("updatesSetSchedule", [change]);
				const updates = this.settingsValue.updates;
				if (change.startupCheckEnabled !== undefined) updates.startupCheckEnabled = change.startupCheckEnabled;
				if (change.periodicCheckEnabled !== undefined) updates.periodicCheckEnabled = change.periodicCheckEnabled;
				if (change.checkIntervalDays !== undefined) {
					updates.checkIntervalDays = Math.min(
						UPDATES_MAX_INTERVAL_DAYS, Math.max(UPDATES_MIN_INTERVAL_DAYS, change.checkIntervalDays));
				}
				// Told once the settings are written, as the backend does.
				this.emit("settingsChanged", clone(this.settingsValue));
				const status = this.updateStatus();
				this.emit("updateStatusChanged", clone(status));
				return clone(status);
			},
			updatesDismiss: async version => {
				this.check("updatesDismiss", [version]);
				this.dismissedUpdateVersion = version;
				const status = this.updateStatus();
				this.emit("updateStatusChanged", clone(status));
				return clone(status);
			},
			updatesInstallStart: async () => {
				this.check("updatesInstallStart");
				// The pipeline runs detached: the progress staged for it arrives
				// as events, and the start answers with its first one.
				const next = this.installProgressQueue.shift()
					?? { stage: "checking", version: null, downloaded: 0, total: null, errorCode: null };
				this.emit("updateInstallProgress", clone(next));
				return clone(next);
			},
			updatesInstallCancel: async () => {
				this.check("updatesInstallCancel");
				return this.nextInstallCancel === null ? null : clone(this.nextInstallCancel);
			},

			openRelease: async url => {
				this.check("openRelease", [url]);
				this.openedReleases.push(url);
			},

			getStorageInfo: async (): Promise<StorageInfo> => {
				this.check("getStorageInfo");
				return {
					configDir: this.configDir,
					soundsDir: this.currentSoundsDir(),
					isDefaultSoundsDir: this.settingsValue.soundsLocation === "",
				};
			},
			openConfigFolder: async () => {
				this.check("openConfigFolder");
			},
			openSoundsFolder: async () => {
				this.check("openSoundsFolder");
			},
			prepareSoundsTransfer: async (path: string | null): Promise<SoundsTransferPrepareInfo> => {
				this.check("prepareSoundsTransfer", [path]);
				// What a test staged stands for the scan of the backend.
				if (this.nextTransferPrepare) return clone(this.nextTransferPrepare);
				const source = this.currentSoundsDir();
				const target = this.transferTarget(path);
				if (this.dirKey(source) === this.dirKey(target)) {
					throw { code: "storage.transferFailed", message: "the sounds are in the folder they were asked for", retryable: false } satisfies CommandErrorDto;
				}
				// There are no files behind the paths of the mock: a sound stands for a
				// megabyte of itself, and the total says how many of them there are.
				return {
					sourcePath: source,
					targetPath: target,
					totalBytes: this.soundsInside(source).length * 1_000_000,
				};
			},
			transferSounds: async (path: string | null, operationId: string): Promise<SoundsTransferResult> => {
				this.check("transferSounds", [path, operationId]);
				// One transfer at a time, as with the backend: the one before is done, and a
				// test that holds it holds everything after it too.
				const total = this.soundsInside(this.currentSoundsDir()).length * 1_000_000;
				const staged = this.transferProgressQueue.shift() ?? [
					{ phase: "preparing", completedBytes: 0, totalBytes: total },
					{ phase: "copying", completedBytes: total, totalBytes: total },
					{ phase: "finalizing", completedBytes: total, totalBytes: total },
				];
				for (const step of staged) {
					this.emit("soundsTransferProgress", { ...step, operationId });
				}
				this.applySoundsTransfer(path);
				return {
					path: this.currentSoundsDir(),
					isDefault: this.settingsValue.soundsLocation === "",
				};
			},
		};
	}

	/** The update state as it is: what the tests staged over the settings, or
	 * a fresh one that has never checked. */
	private updateStatus(): UpdateStatusDto {
		const schedule = this.settingsValue.updates;
		return {
			currentVersion: this.version,
			updateAvailable: this.updateRelease !== null,
			latest: this.updateRelease,
			lastAttemptAt: this.updateAttempt?.at ?? null,
			lastAttemptError: this.updateAttempt?.error ?? null,
			lastCheckAt: this.updateAttempt && this.updateAttempt.error === null ? this.updateAttempt.at : null,
			checking: false,
			startupCheckEnabled: schedule.startupCheckEnabled,
			periodicCheckEnabled: schedule.periodicCheckEnabled,
			checkIntervalDays: schedule.checkIntervalDays,
			dismissedVersion: this.dismissedUpdateVersion,
			installAvailable: this.updateInstallAvailable,
		};
	}

	/** Starts a playable. A hotkey asks softly: what cannot play is not thrown at the user. */
	private launchUuid(uuid: string, softError: boolean): void {
		const node = this.nodeOf(uuid);
		if (!node) throw this.notFound(`Playable ${uuid}`);
		// A group that skips while it plays leaves everything as it is.
		if (isGroup(node) && node.data.busyPolicy === "skipWhenPlaying" && this.isPlaying(node)) return;

		const before = this.snapshotProgress();
		const leaves: MockNode[] = [];
		const choosers: GroupNode[] = [];
		if (!this.choose(node, leaves, choosers)) {
			// Nothing can play: the launch consumes nothing.
			this.progress.clear();
			for (const [groupUuid, state] of before) this.progress.set(groupUuid, state);
			this.emit("playError", "The group is empty.");
			return;
		}
		for (const group of choosers) this.emit("groupProgressChanged", this.viewOf(group));
		this.launch(leaves, softError);
	}
}
