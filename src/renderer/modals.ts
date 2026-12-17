// The base first: the dialogs below extend it as they load (the module is evaluated once,
// in the order of its imports).
import Modal from "./modals/modal";
import ConfirmModal from "./modals/confirmModal";
import GroupModal from "./modals/groupModal";
import MessageModal from "./modals/messageModal";
import MSModal from "./modals/msModal";
import MultiSoundModal from "./modals/multiSoundModal";
import NewsModal from "./modals/newsModal";
import SoundboardModal from "./modals/soundboardModal";
import SoundModal from "./modals/soundModal";

export {
	Modal,
	SoundModal,
	NewsModal,
	MSModal,
	MessageModal,
	ConfirmModal,
	SoundboardModal,
	MultiSoundModal,
	GroupModal,
};

customElements.define("ms-msmodal", MSModal);
customElements.define("ms-newsmodal", NewsModal);
customElements.define("ms-soundmodal", SoundModal);
customElements.define("ms-groupmodal", GroupModal);
customElements.define("ms-messagemodal", MessageModal);
customElements.define("ms-confirmmodal", ConfirmModal);
customElements.define("ms-soundboardmodal", SoundboardModal);
customElements.define("ms-multisoundmodal", MultiSoundModal);
