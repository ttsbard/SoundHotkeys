// The base first: the dialogs below extend it as they load (the module is evaluated once,
// in the order of its imports).
import Modal from "./modals/modal";
import ConfirmModal from "./modals/confirmModal";
import GroupModal from "./modals/groupModal";
import HotkeyConflictModal from "./modals/hotkeyConflictModal";
import MessageModal from "./modals/messageModal";
import MSModal from "./modals/msModal";
import MovePlayableModal from "./modals/movePlayableModal";
import MultiSoundModal from "./modals/multiSoundModal";
import NewsModal from "./modals/newsModal";
import SoundboardModal from "./modals/soundboardModal";
import SoundModal from "./modals/soundModal";
import SoundsTransferModal from "./modals/soundsTransferModal";
import UpdateInstallModal from "./modals/updateInstallModal";
import { registerErrorModal } from "./util/errorModal";

export {
	Modal,
	SoundModal,
	NewsModal,
	MSModal,
	MessageModal,
	ConfirmModal,
	HotkeyConflictModal,
	SoundboardModal,
	MultiSoundModal,
	MovePlayableModal,
	GroupModal,
	SoundsTransferModal,
	UpdateInstallModal,
};

customElements.define("ms-msmodal", MSModal);
customElements.define("ms-newsmodal", NewsModal);
customElements.define("ms-soundmodal", SoundModal);
customElements.define("ms-groupmodal", GroupModal);
customElements.define("ms-messagemodal", MessageModal);
customElements.define("ms-confirmmodal", ConfirmModal);
customElements.define("ms-hotkeyconflictmodal", HotkeyConflictModal);
customElements.define("ms-soundboardmodal", SoundboardModal);
customElements.define("ms-multisoundmodal", MultiSoundModal);
customElements.define("ms-moveplayablemodal", MovePlayableModal);
customElements.define("ms-soundstransfermodal", SoundsTransferModal);
customElements.define("ms-updateinstallmodal", UpdateInstallModal);

registerErrorModal((title, text) => {
	void new MessageModal(title, text, true).open();
});
