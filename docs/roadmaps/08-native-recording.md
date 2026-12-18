# 08. Запись сочетаний на Windows без лишней прослойки

[К плану](README.md) · [Сценарии назначения](02-recording.md) · [Хоткеи и фокус](01-focus.md)

**Статус — пересмотрено (отказ от `inputs` и глобального подавления).** Первый проект — MegaSoundboard Rust (SoundHotkeys).

## Выводы после проверки `inputs 0.1.1`

1. **Глобальное подавление чужих программ не нужно.** Блокировать `CallNextHookEx` на уровне системы ради того, чтобы не сработал Discord, избыточно и ненадёжно (Discord/игры с Raw Input `WM_INPUT` или правами администратора всё равно обходят `WH_KEYBOARD_LL`). На время записи достаточно:
   - приостанавливать срабатывание **собственных** хоткеев SoundHotkeys (`recorder.is_active()`),
   - глушить события внутри собственного окна (`preventDefault` / `stopImmediatePropagation` в `keyRecorder.ts`), чтобы клавиши не печатались в поля и первый `Escape` отменял только запись.
2. **Вторая библиотека (`inputs 0.1.1`) избыточна.** В `crates/ms-input/src/hook/platform.rs` уже есть собственный `WH_KEYBOARD_LL` на `windows 0.58`. Второй хук от `inputs` дублирует поток и хук, тянет `windows-sys`, а из-за трансляции только по `scanCode` без `vkCode` даёт расхождения с `crates/ms-core/src/keys.rs` (`Pause` совпадает с `NumLock`, `F13..F24` и медиа-клавиши требуют отдельного маппинга, `Numpad` при выключенном Num Lock даёт другой код).
3. **Numpad и совместимость со старыми профилями сохраняются штатным хуком.** `ms_core::keys::by_vk` + `numpad_twin` уже корректно различают `Enter`/`Numpad Enter`, `Left`/`Right` модификаторы и `Numpad` в обоих состояниях `Num Lock`.

## План доработки

### 1. Убрать `inputs` и оставить один штатный хук в `ms-input`

- [ ] Удалить `inputs` из `crates/ms-input/Cargo.toml`, убрать `crates/ms-input/src/native_recorder.rs` и `crates/ms-input/examples/inputs_probe.rs`.
- [ ] В `crates/ms-input/src/lib.rs` вернуть единый путь через штатный `Win32Input` (`hook::KeyboardHook` + `KeyTracker` + `KeyRecorder`), без второго слушателя.
- [ ] Сохранить в `keyboard_proc` штатный `CallNextHookEx` (без глобального `Suppress`), фильтрацию собственного виртуального PTT (`PTT_EXTRA_INFO`) и неблокирующий `try_send` в диспетчер.

### 2. Надёжность записи и диагностика штатного хука

- [ ] Проверить и закрыть причину застревания счётчиков `(6, 0, 6)` в `hook/platform.rs`: логировать ошибки `SetWindowsHookExW`/`GetMessageW`/`UnhookWindowsHookEx`, отслеживать переполнение канала (`DROPPED_KEYS`) и состояние потока хука.
- [ ] В `recorder.rs` и `lib.rs` гарантировать завершение/отмену сессии при `Escape`, кнопке «Отмена», смене поля, потере фокуса, сворачивании в трей, закрытии формы и аварийном тайм-ауте в Rust — без ложного срабатывания хоткея при отпускании удержанных модификаторов.
- [ ] Проверить на физической клавиатуре `Numpad 0..9` (Num Lock вкл/выкл), `Numpad Enter`, `Enter`, левый/правый `Ctrl`/`Alt`/`Shift`, навигацию и смену раскладки.

### 3. Контракт Tauri и упрощение интерфейса

- [ ] В `src/renderer/elements/keyRecorder.ts` при `hookAvailable: true` не запускать таймер `250 мс` и не собирать сочетание из DOM (источник правды — `keyRecordingProgress` из Rust); DOM-сбор оставить только как fallback при `hookAvailable: false`.
- [ ] Первый `Escape` отменяет только запись и не закрывает модальное окно/настройки.
- [ ] Оставить в журнале состояние сессии, счётчики хука, ошибки и причину остановки; убрать временные `[rec-debug]` логи с содержимым нажатий.

### 4. Приёмка

- [ ] Rust: `.\scripts\cargo.ps1 test -p ms-input` и `.\scripts\cargo.ps1 check --workspace`.
- [ ] Интерфейс: `npm test` и `npm run build`.
- [ ] В собранном приложении (`.\scripts\build.ps1 -Mode debug`): запись/отмена для звуков, групп, панелей, быстрых действий и PTT, проверка `Numpad`, сохранение профиля, перезапуск, трей и серия циклов запись/отмена подряд.
