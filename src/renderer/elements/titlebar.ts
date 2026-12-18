import { bindLanguage, t } from "../../i18n";

export default class Titlebar extends HTMLElement {

	connectedCallback(): void {
		// The icon of the application comes with the page. Its press says «About» and opens
		// the same dialog as the button at the foot of the sidebar: the wiring of it lives in
		// `src/renderer/index.ts`, which finds the button by its id.

		// The name of the application is not translated.
		const title = document.createElement("span");
		title.textContent = this.getAttribute("main") ?? "SoundHotkeys";

		const btnClose = document.createElement("button");
		const btnMin = document.createElement("button");

		btnClose.textContent = "close";
		btnClose.classList.add("red");
		btnClose.onclick = (): void => {
			window.actions.close();
		};

		btnMin.textContent = "horizontal_rule";
		btnMin.onclick = (): void => {
			window.actions.minimize();
		};

		this.append(title, btnClose, btnMin);

		// The commands say what they do in the language of the interface, and can be reached
		// with the keyboard: no tab index of their own keeps them away, and the label is read
		// aloud and said where the pointer rests.
		this.detachLanguage = bindLanguage(() => {
			const close = t("window.close");
			btnClose.setAttribute("aria-label", close);
			btnClose.setAttribute("title", close);
			const minimize = t("window.minimize");
			btnMin.setAttribute("aria-label", minimize);
			btnMin.setAttribute("title", minimize);
		});

		// The window is dragged by a press on the titlebar that is not a command, and the
		// double click of it does nothing: the window is never maximized from here. Dragging
		// goes through the transport, which knows the window API; the drag region of Tauri
		// (`data-tauri-drag-region`) is not used, for it is the one that maximizes on a
		// double click.
		this.addEventListener("mousedown", e => {
			if (e.button !== 0 || e.detail !== 1) return;
			if ((e.target as HTMLElement).closest("button")) return;
			// Prevents the text cursor.
			e.preventDefault();
			window.actions.startWindowDrag();
		});
	}

	private detachLanguage: (() => void) | null = null;

	disconnectedCallback(): void {
		this.detachLanguage?.();
		this.detachLanguage = null;
	}
}
