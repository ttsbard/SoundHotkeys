import { Event, ExposedEvent } from "../../shared/events";

export default class FileSelector extends HTMLElement {
    readonly hint: string;
    readonly type: "folder" | "sound";

    /** Raised when the user changed the value: entered one and let go of the field, or picked
     * one in the dialog of the system. Setting `value` from code raises nothing. */
    get onValueChanged(): ExposedEvent<string> { return this._onValueChanged.expose(); }
    private _onValueChanged = new Event<string>();

    private _value = "";
    /** The path the field holds: the last one the user entered or let go of, or the one set
     * from code. */
    get value(): string {
        return this._value;
    }
    set value(v: string) {
        this._value = v;
        if (this.isConnected) this.inputElement.value = v;
    }

    /** What the field shows right now: a path still being typed included, which is not the
     * value until the user enters it or lets go of the field. */
    get text(): string {
        return this.inputElement.value;
    }

    private inputElement!: HTMLInputElement;

    constructor(hint: string, type: "folder");
    constructor(hint: string, type: "sound");
    constructor(hint: string, type: "folder" | "sound") {
        super();
        this.hint = hint;
        this.type = type;
    }

    protected connectedCallback(): void {
        this.inputElement = document.createElement("input");
        this.inputElement.type = "text";
        this.inputElement.placeholder = this.hint;
        this.inputElement.value = this.value;
        this.inputElement.classList.add("fileselector-input");

        this.inputElement.addEventListener("change", () => {
            this.value = this.inputElement.value;
            this._onValueChanged.raise(this.value);
        });

        const button = document.createElement("button");
        const icon = document.createElement("i");
        icon.innerText = "folder";
        icon.style.fontSize = "18px";
        icon.style.fontVariationSettings = "'opsz' 20;";
        button.classList.add("fileselector-button");
        button.onclick = (): void => void this.browseFile();
        button.append(icon);

        this.append(this.inputElement, button);
    }

    async browseFile(): Promise<void> {
        if (this.type == "sound") {
            const paths = await window.actions.browseSounds();
            if (paths.length > 0) {
                this.value = paths[0]!;
                this._onValueChanged.raise(this.value);
            }
        }
        else {
            const path = await window.actions.browseFolder();
            if (path) {
                this.value = path;
                this._onValueChanged.raise(this.value);
            }
        }
    }

    warn(): void {
        if (this.inputElement.classList.contains("warn")) return;
        this.inputElement.classList.add("warn");
        setTimeout(() => {
            this.inputElement.classList.remove("warn");
        }, 400);
    }
}
