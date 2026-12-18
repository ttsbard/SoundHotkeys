/* The types of the project are DOM-only: the one read of a file the tests do (the
   stylesheet of the card, brought to the document by its layout test) is declared here. */

declare module "node:fs" {
	export function readFileSync(path: string, encoding: "utf8"): string;
}
