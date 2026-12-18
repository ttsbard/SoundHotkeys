import { defineConfig } from "vitest/config";

export default defineConfig({
	test: {
		// The elements are custom elements of a real document: they need a DOM.
		environment: "jsdom",
		// VM contexts, not worker threads: the threads pool does not survive more than one
		// test file on this machine (a suite of two files already loses the runner of the
		// second), while a VM per file keeps the isolation and runs the same tests.
		pool: "vmThreads",
		include: ["tests/**/*.test.ts"],
		setupFiles: ["tests/helpers/dom.ts"],
		restoreMocks: true,
	},
});
