/**
 * The error channel of the commands (after `src/ipc/commandError.ts` of `app-tts-v2`).
 *
 * A command that fails rejects with a plain `CommandErrorDto`, the `CommandError` envelope the
 * backend serializes: `{ code, message, retryable }`. The code names the failure in the error
 * registry and has a message of its own under `errors.<code>` in the catalogs; the text of the
 * backend is for the logs and is never shown as it is.
 */

import { hasMessage, t, type MessageKey } from "../i18n";

export interface CommandErrorDto {
	code: string;
	message: string;
	retryable: boolean;
}

export class IpcCommandError extends Error {
	readonly code: string;
	readonly retryable: boolean;

	constructor({ code, message, retryable }: CommandErrorDto) {
		super(message);
		this.name = "IpcCommandError";
		this.code = code;
		this.retryable = retryable;
	}
}

/**
 * An error thrown in the frontend whose message is already translated through `t()`.
 * `presentCommandError` trusts and shows it; anything else stays behind the localized
 * fallback.
 */
export class LocalizedError extends Error {
	constructor(message: string) {
		super(message);
		this.name = "LocalizedError";
	}
}

/** The code of what the frontend could not make sense of: a string, an `Error`, a command the
 * backend does not have. */
export const UNKNOWN_COMMAND_ERROR = "ipc.unknown";

export function isCommandErrorDto(value: unknown): value is CommandErrorDto {
	if (!value || typeof value !== "object") return false;
	const candidate = value as Partial<CommandErrorDto>;
	return typeof candidate.code === "string"
		&& typeof candidate.message === "string"
		&& typeof candidate.retryable === "boolean";
}

/** Any rejection as a command error. Tauri rejects with the plain envelope, not with an
 * `Error`, and with a string when the command does not exist. */
export function normalizeCommandError(value: unknown): IpcCommandError {
	if (value instanceof IpcCommandError) return value;
	if (isCommandErrorDto(value)) return new IpcCommandError(value);

	return new IpcCommandError({
		code: UNKNOWN_COMMAND_ERROR,
		message: typeof value === "string"
			? value
			: value instanceof Error ? value.message : "Unknown command error",
		retryable: false,
	});
}

/** The message of the user for an error: the translation of its code when the catalogs have
 * one, the message of a `LocalizedError` as it is, and otherwise `fallback` (already
 * translated by the caller). */
export function presentCommandError(error: unknown, fallback: string): string {
	if (error instanceof LocalizedError && error.message) return error.message;
	const normalized = normalizeCommandError(error);
	const key = `errors.${normalized.code}` as MessageKey;
	if (hasMessage(key)) return t(key);
	return fallback;
}

/** The error for the console: the code, the text of the backend and whether it is worth
 * asking again. */
export function describeCommandError(error: unknown): string {
	const normalized = normalizeCommandError(error);
	return `[${normalized.code}] ${normalized.message}${normalized.retryable ? " (retryable)" : ""}`;
}

/**
 * What to show for a `playError` event. Its payload is a code of the error registry once the
 * backend sends codes, and until then the free-text reason of the backend, which stays a
 * system detail: it is shown as it is, under a localized title.
 */
export function presentPlayError(reason: string): string {
	const key = `errors.${reason}` as MessageKey;
	if (hasMessage(key)) return t(key);
	return reason;
}
