/**
 * The theme of the window: what `vars.css` reads off the root element.
 *
 * The palette of the dark theme is what `:root` defines; the light one overrides it under
 * `:root[data-theme="light"]`. The attribute is set from the profile when the window is
 * created — at startup and every time it comes back from the tray — and again on every
 * `settingsChanged`, so a theme saved elsewhere follows too.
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
