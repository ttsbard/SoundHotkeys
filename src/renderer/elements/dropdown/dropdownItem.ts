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
        node.innerHTML = this.text;
        this.append(node);
        this.didConnect = true;
    }
}
