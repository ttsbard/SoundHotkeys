import { defineConfig } from "vitest/config";

export default defineConfig({
	test: {
		// The elements are custom elements of a real document: they need a DOM.
		environment: "jsdom",
		include: ["tests/**/*.test.ts"],
		setupFiles: ["tests/helpers/dom.ts"],
		restoreMocks: true,
	},
});
