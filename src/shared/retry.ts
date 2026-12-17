/** How long to keep asking for something the backend may not be ready to give. */
export interface RetryOptions {
	/** How many times the request is made before giving up. */
	attempts?: number;
	/** The wait between two attempts. */
	delayMs?: number;
}

/**
 * Asks again for what a window that loaded before the backend was set up cannot get yet. A
 * hidden Tauri window can finish loading a few milliseconds before the setup callback
 * registered the state that was already built from the persisted settings; without the
 * retries the window would stay without it for the whole session.
 *
 * Rejects with the last error when every attempt failed.
 */
export async function withRetry<T>(request: () => Promise<T>, options: RetryOptions = {}): Promise<T> {
	const attempts = options.attempts ?? 20;
	const delayMs = options.delayMs ?? 25;

	let lastError: unknown;
	for (let attempt = 0; attempt < attempts; attempt++) {
		try {
			return await request();
		} catch (error) {
			lastError = error;
			await new Promise<void>(resolve => window.setTimeout(resolve, delayMs));
		}
	}
	throw lastError;
}
