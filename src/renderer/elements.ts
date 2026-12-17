import Slider from "./elements/slider";
import KeyRecorder from "./elements/keyRecorder";
import Titlebar from "./elements/titlebar";
import Toggler from "./elements/toggler";
import TextField from "./elements/textField";
import InfoBalloon from "./elements/infoBalloon";
import FileSelector from "./elements/fileSelector";
import SoundboardItem from "./elements/soundboardItem";
import SoundboardList from "./elements/soundboardList";
import Dropdown from "./elements/dropdown";
import Tooltip from "./elements/tooltip";
import SearchBox from "./elements/searchBox";
import IconButton from "./elements/iconButton";
import Seekbar from "./elements/seekbar";
import MessageHost from "./elements/messageHost";
import Draggable from "./elements/draggable";
import FileDropArea from "./elements/fileDropArea";
import PlayableContainer from "./elements/playableContainer";
import PlayableItem from "./elements/playableItem";
import PlayableList from "./elements/playableList";
import DraggableHint from "./elements/draggableHint";
import GroupRow, { GroupDragGhost } from "./elements/groupRow";
import SettingsForm from "./settingsForm";

export {
	KeyRecorder,
	Slider,
	Toggler,
	Titlebar,
	TextField,
	InfoBalloon,
	FileSelector,
	SoundboardItem,
	SoundboardList,
	Dropdown,
	Tooltip,
	SearchBox,
	IconButton,
	Seekbar,
	MessageHost,
	Draggable,
	FileDropArea,
	PlayableContainer,
	PlayableItem,
	PlayableList,
	GroupRow,
	GroupDragGhost,
	SettingsForm,
};

/**
 * The order matters. The script is a module: it runs once the page is parsed, so every
 * element of `index.html` is upgraded the moment its definition is registered, and its
 * `connectedCallback` may build other elements of this list. What an element builds has to be
 * defined before it: the tooltip before the icon button and the slider, both before the
 * seekbar, and the controls before the settings form, which builds all of them.
 */
const definitions: [string, CustomElementConstructor][] = [
	["ms-tooltip", Tooltip],
	["ms-iconbutton", IconButton],
	["ms-slider", Slider],
	["ms-infoballoon", InfoBalloon],
	["ms-dropdown", Dropdown],
	["ms-keyrecorder", KeyRecorder],
	["ms-searchbox", SearchBox],
	["ms-soundboard", SoundboardItem],
	["ms-soundboardlist", SoundboardList],
	["ms-textfield", TextField],
	["ms-toggler", Toggler],
	["ms-titlebar", Titlebar],
	["ms-draggablehint", DraggableHint],
	["ms-sound", PlayableItem],
	["ms-filedroparea", FileDropArea],
	["ms-fileselector", FileSelector],
	["ms-soundcontainer", PlayableContainer],
	["ms-grouprow", GroupRow],
	["ms-soundlist", PlayableList],
	["ms-seekbar", Seekbar],
	["ms-message-host", MessageHost],
	["ms-settings", SettingsForm],
];

for (const d of definitions) {
	customElements.define(d[0], d[1]);
}
