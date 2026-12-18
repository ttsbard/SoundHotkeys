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
	["Home", 3655], ["ArrowUp", 57416], ["PageUp", 3657], ["ArrowLeft", 57419],
	["ArrowRight", 57421], ["End", 3663], ["ArrowDown", 57424], ["PageDown", 3665],
	["Insert", 3666], ["Delete", 3667],
]);

/** The profile code of a key as it goes down, in the format of `ms_core::keys::by_vk`: what a
 * recorder without a hook saves. Asked of the keydown alone: the code is the key's to keep,
 * and its keyup is found by the physical `event.code`, never coded again — a key of the
 * numeric keypad comes up under another `key` when Num Lock was toggled under it. */
export function recordingCode(event: KeyboardEvent): number | undefined {
	// With Num Lock off Windows reports a non-extended navigation key.
	if (event.code === "Numpad5" && event.key === "Clear") return 57420;
	if (event.code.startsWith("Numpad") && navigation.has(event.key)) {
		return 0xee00 + (navigation.get(event.key)! & 0xff);
	}
	return codes.get(event.code) ?? navigation.get(event.code);
}
