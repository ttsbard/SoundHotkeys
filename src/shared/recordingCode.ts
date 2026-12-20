// Physical KeyboardEvent codes, in the profile format used by ms_core::keys::by_vk.
const codes = new Map<string, number>();
function row(first: number, names: string): void {
	names.split(" ").forEach((name, i) => codes.set(name, first + i));
}
row(2, "Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Digit0 Minus Equal Backspace Tab");
row(16, "KeyQ KeyW KeyE KeyR KeyT KeyY KeyU KeyI KeyO KeyP BracketLeft BracketRight Enter ControlLeft");
row(30, "KeyA KeyS KeyD KeyF KeyG KeyH KeyJ KeyK KeyL Semicolon Quote Backquote ShiftLeft Backslash");
row(44, "KeyZ KeyX KeyC KeyV KeyB KeyN KeyM Comma Period Slash ShiftRight NumpadMultiply AltLeft Space CapsLock");
row(59, "F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 NumLock ScrollLock");
row(71, "Numpad7 Numpad8 Numpad9 NumpadSubtract Numpad4 Numpad5 Numpad6 NumpadAdd Numpad1 Numpad2 Numpad3 Numpad0 NumpadDecimal");
row(87, "F11 F12");
row(91, "F13 F14 F15");
row(99, "F16 F17 F18 F19 F20 F21 F22 F23 F24");
row(3612, "NumpadEnter ControlRight");
row(3637, "NumpadDivide");
row(3639, "PrintScreen AltRight");
row(3653, "Pause IntlBackslash");
row(3675, "MetaLeft MetaRight ContextMenu");

const navigation = new Map([
	["Home", 199], ["ArrowUp", 200], ["PageUp", 201], ["ArrowLeft", 203],
	["ArrowRight", 205], ["End", 207], ["ArrowDown", 208], ["PageDown", 209],
	["Insert", 210], ["Delete", 211], ["Clear", 57420],
]);

/** Use the navigation meaning Windows delivered, including Shift inversions. */
export function isNumpadNavigation(event: KeyboardEvent): boolean {
	return event.code.startsWith("Numpad") && navigation.has(event.key);
}

export function recordingCode(event: KeyboardEvent): number | undefined {
	if (isNumpadNavigation(event)) return undefined;
	if (event.code === "NumpadEnter") return codes.get("Enter");
	return codes.get(event.code) ?? navigation.get(event.code);
}

export function modifiers(event: KeyboardEvent): number[] {
	const result: number[] = [];
	if (event.ctrlKey) result.push(29);
	if (event.altKey) result.push(56);
	if (event.shiftKey) result.push(42);
	if (event.metaKey) result.push(3675);
	return result;
}
