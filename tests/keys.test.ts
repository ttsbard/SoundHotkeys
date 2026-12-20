import { describe, expect, test } from "vitest";
import Keys from "../src/shared/keys";

describe("Windows shortcut identity", () => {
	test("an old End conflicts with dedicated End but never NumPad 1", () => {
		const old = [61007, 3613];
		expect(Keys.equals(old, [29, 207])).toBe(true);
		expect(Keys.equals(old, [157, 3663])).toBe(true);
		expect(Keys.equals(old, [29, 79])).toBe(false);
		expect(Keys.equals(old, [29, 207], true)).toBe(false);
		expect(old).toEqual([61007, 3613]);
		expect(Keys.getKeyName(61007)).toBe("End");
	});

	test("normalizes modifier sides and Enter without swallowing unknown codes", () => {
		expect(Keys.equals([54, 220, 3612], [3675, 42, 28])).toBe(true);
		expect(Keys.equals([29, 29], [29, 37])).toBe(false);
		expect(Keys.equals([123456], [123457])).toBe(false);
		expect(Keys.getKeyName(123456)).toBe("#123456");
	});
});
