/**
 * The sounds of the interface itself: keybinds switched on or off, a launch that failed.
 * They are the window's, not the soundboard's: the backend does not play them.
 */

import errorUrl from "../res/audio/error.wav";
import offUrl from "../res/audio/off.wav";
import onUrl from "../res/audio/on.wav";

export type UISound = "on" | "off" | "error";

const urls: Record<UISound, string> = {
	on: onUrl,
	off: offUrl,
	error: errorUrl,
};

let element: HTMLAudioElement | null = null;

export function playUiSound(sound: UISound): void {
	// Created on first use: an audio element has no reason to exist before a sound is played.
	element ??= new Audio();
	element.src = urls[sound];
	element.load();
	// Without an output, or before the window was ever used, the webview refuses: the hint
	// is not worth an error.
	void element.play().catch(() => undefined);
}
