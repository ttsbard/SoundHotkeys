/**
 * The theme of the window: what `vars.css` reads off the root element.
 *
 * The palette of the dark theme is what `:root` defines; the light one overrides it under
 * `:root[data-theme="light"]`. The attribute is set from the profile when the window starts
 * — at startup and every time it comes back from the tray, the window being made anew — and
 * from then on by the settings form, with the theme its list shows: what is saved, told from
 * wherever it was saved, or a pick of the form on its way (`settingsForm.ts`).
 */

import type { Theme } from "../../shared/models/dataInterfaces";

/** Shows the colors of the theme given; the dark one is what the page starts with. */
export function applyTheme(theme: Theme): void {
	if (theme === "light") document.documentElement.setAttribute("data-theme", "light");
	else document.documentElement.removeAttribute("data-theme");
}

/** The theme the window shows now. */
export function currentTheme(): Theme {
	return document.documentElement.hasAttribute("data-theme") ? "light" : "dark";
}
