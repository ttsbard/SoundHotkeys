/**
 * What the document of the tests cannot do.
 *
 * jsdom has no media elements: the sounds of the interface itself (a keybind switched on or
 * off, a launch that failed) have nothing to play on. They are not what the tests listen for.
 *
 * It has no rendered text either: `innerText` is not implemented at all, and the interface
 * writes its text with it. A text is the same text here whether it is read as rendered or not.
 */

class SilentAudio {
	src = "";
	load(): void { /* Nothing to decode. */ }
	play(): Promise<void> { return Promise.resolve(); }
}

Object.defineProperty(globalThis, "Audio", { value: SilentAudio, configurable: true, writable: true });

Object.defineProperty(HTMLElement.prototype, "innerText", {
	configurable: true,
	get(this: HTMLElement): string { return this.textContent ?? ""; },
	set(this: HTMLElement, text: string) { this.textContent = text; },
});
