export class DropdownItem extends HTMLElement {
    private didConnect = false;

    constructor(
        public readonly text: string,
        public readonly value: unknown,
    ) {
        super();
    }

    protected connectedCallback(): void {
        // Said once: taken out of the document and put back, the item still holds its text.
        if (this.didConnect) return;
        const node = document.createElement("span");
        // Device names, language packs and translated labels are data, not markup: read as
        // text, HTML in them stays literal instead of becoming elements.
        node.textContent = this.text;
        this.append(node);
        this.didConnect = true;
    }
}
