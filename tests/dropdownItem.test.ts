/**
 * The text of a dropdown item is data, not markup: device names, language packs and
 * translated labels reach it, and HTML inside must stay literal — held as text, never
 * turned into elements (`P1-4`, the old `innerHTML` fill).
 */

import { expect, test } from "vitest";
// Loading the dropdown registers `ms-dropdownitem`, the way the interface loads it.
import { DropDownItem } from "../src/renderer/elements/dropdown";

test("holds a script-bearing tag as literal text, making no element of it", () => {
	const item = new DropDownItem("<img src=x onerror=alert(1)>", "img");
	document.body.append(item);
	expect(item.querySelector("img")).toBeNull();
	expect(item.children).toHaveLength(1);
	expect(item.firstElementChild!.childElementCount).toBe(0);
	expect(item.textContent).toBe("<img src=x onerror=alert(1)>");
});

test("holds plain tags as literal text, making no element of them", () => {
	const item = new DropDownItem("<b>test</b>", "b");
	document.body.append(item);
	expect(item.querySelector("b")).toBeNull();
	expect(item.textContent).toBe("<b>test</b>");
});
