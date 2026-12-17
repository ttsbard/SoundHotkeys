import { defineConfig } from "vite";

export default defineConfig({
	// The Tauri shell loads the page from here (`dist/`); Vite's own paths and file names.
	clearScreen: false,
	server: {
	// The port the Tauri shell points its dev URL at, and no other: a different one would
	// leave the shell waiting for a page that is not there.
	port: 1420,
		strictPort: true,
	},
	build: {
		outDir: "dist",
		emptyOutDir: true,
		// What the WebView2 of Tauri runs.
		target: "es2022",
	},
});
