/**
 * Whether a text field of the window holds the focus while the window itself holds it.
 *
 * Said to the backend once it changes (`setTextInputActive`): the keys the user types while
 * it is true set no hotkey off. What the keybinds toggler switched is not touched here: the
 * hotkeys switched off by hand stay off, whatever the focus does.
 */

/** The kinds of input that carry a click or a choice, and take no text of the user. */
const nonTextTypes = new Set([
	"button", "checkbox", "color", "file", "hidden", "image", "radio", "range", "reset", "submit",
]);

/** Whether the element is one the user types text into. */
function isEditableTextElement(element: Element | null): boolean {
	if (element instanceof HTMLTextAreaElement) return !element.disabled && !element.readOnly;
	if (element instanceof HTMLInputElement) {
		return !element.disabled && !element.readOnly && !nonTextTypes.has(element.type);
	}
	// `isContentEditable` is asked for itself: it is only true on an element the user types into.
	return element instanceof HTMLElement && element.isContentEditable === true;
}

let windowFocused = false;
/** What was said to the backend last: said again only when it changed. */
let sentActive = false;
let listening = false;

function update(): void {
	const active = windowFocused && isEditableTextElement(document.activeElement);
	if (active === sentActive) return;
	sentActive = active;
	void window.actions.setTextInputActive(active);
}

const onWindowFocusChanged = (focused: boolean): void => {
	windowFocused = focused;
	update();
};

const onWindowFocus = (): void => {
	windowFocused = true;
	update();
};

const onWindowBlur = (): void => {
	windowFocused = false;
	update();
};

const onDocumentFocusIn = (): void => {
	update();
};

const onDocumentFocusOut = (): void => {
	// The element that takes the focus next has it only once the event is over: waited for.
	queueMicrotask(update);
};

/** Starts following the focus of the fields. Runs again without harm: what was followed before is let go. */
export function initTextInputFocusTracking(): void {
	stopTextInputFocusTracking();
	windowFocused = document.hasFocus();
	sentActive = false;
	listening = true;
	window.events.windowFocusChanged.addHandler(onWindowFocusChanged);
	window.addEventListener("focus", onWindowFocus);
	window.addEventListener("blur", onWindowBlur);
	document.addEventListener("focusin", onDocumentFocusIn);
	document.addEventListener("focusout", onDocumentFocusOut);
}

/** Lets the focus go: nothing more is said about it until it is followed again. */
export function stopTextInputFocusTracking(): void {
	if (!listening) return;
	listening = false;
	window.events.windowFocusChanged.removeHandler(onWindowFocusChanged);
	window.removeEventListener("focus", onWindowFocus);
	window.removeEventListener("blur", onWindowBlur);
	document.removeEventListener("focusin", onDocumentFocusIn);
	document.removeEventListener("focusout", onDocumentFocusOut);
}
