# 10. Папки и перенос звуков

[К плану](README.md) · [Настройки](06-settings-gemini.md)

Перенос концепции раздела **«Папки»** и безопасного переноса данных из `app-tts-v2` (`d:\RustProjects\app-tts-v2`) в `SoundHotkeys`.

## Архитектурные решения

1. **Единый раздел «Папки» в настройках (`src/renderer/settingsForm.ts`)**:
   - **Папка конфигурации** (`Storage::dir()`, по умолчанию `%APPDATA%\SoundHotkeys`, где лежат `settings.json`, `soundboards.json`, `PlaybackState.json`, `logs/`): отображение пути и кнопка **«Открыть»**.
   - **Папка со звуками** (`storage.sounds_location(&settings)`, по умолчанию `<config_dir>\SoundHotkeys\Sounds`): отображение пути и три кнопки — **«Открыть»**, **«Изменить…»** (системный диалог выбора папки) и **«Сбросить»** (сброс на стандартную папку, активна только когда задана нестандартная папка).
   - Ручной текстовый ввод `FileSelector` для `soundsLocation` в настройках убирается: смена папки идёт только через «Изменить…» или «Сбросить» с обязательным подтверждением переноса.

2. **Идентичный перенос звуков (`src-tauri/src/commands/storage.rs` + `storage_transfer.rs`)**:
   - Поведение и UX полностью повторяют `storage_transfer.rs` / `DataTransferModal.vue` / `useDataTransfer.ts` из `app-tts-v2`:
     - **Подготовка (`prepare_sounds_transfer`)**: проверяет целевой путь (не пустой, абсолютный, не совпадает с текущим, не вложен в текущий и не содержит его, не `config_dir` кроме стандартной `Sounds`, не symlink/reparse при необходимости, целевая папка пуста или не содержит конфликтующих данных — иначе ошибка), сканирует текущую папку со звуками и возвращает `{ sourcePath, targetPath, totalBytes }`.
     - **Подтверждение (`confirm`)**: модальное окно показывает, что звуки переносятся в целевую папку, текущее расположение и общий объём данных, с кнопками **«Отмена»** и **«Перенести»** (без дополнительных опций и чекбоксов).
     - **Перенос (`transfer_sounds`)**: блокирует параллельный запуск, копирует файлы чанками с отправкой события прогресса `sounds-transfer-progress` (`preparing` → `copying` → `finalizing`, `completedBytes`, `totalBytes`), обновляет `soundsLocation` в `settings.json`.
     - **Специфика SoundHotkeys (`soundboards.json`)**: при успешном переносе в `soundboards.json` через `Core` обновляются пути (`path`) у всех звуков, которые находились внутри старой `sounds_location` (заменяется префикс старой папки на новую). Внешние звуки и `linkedFolder` не затрагиваются. Исходные файлы в старой папке удаляются только после успешного копирования и сохранения `settings.json` и `soundboards.json`.
     - **Ошибка (`error`)**: сообщение об ошибке с кнопками **«Повторить»** и **«Закрыть»**. Во время фазы `transferring` закрытие модалки (кнопка/Escape/клик по фону) заблокировано.

## План работ

### Этап 1. Backend (Rust / Tauri)

- [x] Реализовать модуль безопасного переноса звуков (`src-tauri/src/storage_transfer.rs` по образцу `d:\RustProjects\app-tts-v2\src-tauri\src\storage_transfer.rs`): валидация путей, планирование (`total_bytes`), пошаговое копирование с прогрессом и безопасная очистка источника после сохранения.
- [x] Добавить команды в `src-tauri/src/commands/storage.rs` и зарегистрировать их в `commands/mod.rs` и `ipc.rs`:
  - `get_storage_info` → `{ configDir, soundsDir, isDefaultSoundsDir }`
  - `open_config_folder` (создаёт при необходимости и открывает `Storage::dir()` через `tauri_plugin_opener::open_path`)
  - `open_sounds_folder` (создаёт при необходимости и открывает текущий `sounds_location`)
  - `prepare_sounds_transfer(path: Option<String>)` → `{ sourcePath, targetPath, totalBytes }`
  - `transfer_sounds(path: Option<String>, operation_id: String)` → `{ path, isDefault }`
- [x] Добавить в `Core` обновление `soundsLocation` и переписывание путей перенесённых звуков в `soundboards.json` (только тех, чей `path` лежит внутри старой `sounds_location`).

### Этап 2. IPC, Transport и Mock

- [x] Добавить контракты команд и события `soundsTransferProgress` в `src/shared/ipcActions.ts`, `src/shared/ipcEvents.ts`, `src/shared/interfaces.ts` (или `dataInterfaces.ts`), `src/transport/commands.ts`, `src/transport/tauri.ts`.
- [x] Реализовать поддержку новых команд в `src/transport/mock.ts` для dev-сервера и автотестов.

### Этап 3. Frontend UI и локализация

- [x] Заменить секцию `settings.soundsLocation` в `src/renderer/settingsForm.ts` на общий раздел **«Папки»** (`settings.folders`) с двумя строками: **«Папка конфигурации»** (путь + «Открыть») и **«Папка со звуками»** (путь + «Открыть», «Изменить…», «Сбросить»).
- [x] Реализовать модалку переноса (`src/renderer/modals/soundsTransferModal.ts`) со стадиями `preparing` → `confirm` → `transferring` → `error` (по паттерну `UpdateInstallModal` и `DataTransferModal.vue`).
- [x] Добавить стили в `src/res/css/Settings.css` и `src/res/css/Modal.css` с поддержкой тёмной и светлой тем (`vars.css`).
- [x] Обновить `locales/ru.json` и `locales/en.json`.

### Этап 4. Тесты и документация

- [x] Rust: юнит- и интеграционные тесты в `storage_transfer.rs` и `tests.rs` (валидация путей, подсчёт байтов, перенос, переписывание путей в `soundboards.json` без затрагивания внешних путей, сброс на стандартную папку, отказ при конфликте).
- [x] Frontend (Vitest):
  - обновить `tests/settings.test.ts` (клик по **«Открыть»** у папки конфигурации и у папки со звуками, смена через «Изменить…», сброс через «Сбросить», обновление состояния и доступность кнопки сброса);
  - добавить тесты модалки/сессии переноса (аналогично `useDataTransfer.test.ts` в `app-tts-v2`: `preparing` → `confirm` → `transferring` с прогрессом → `success`, отмена, Escape, ошибка и `retry`).
- [x] Проверить `.\scripts\cargo.ps1 test --workspace`, `npm test` и `npm run build`.
- [x] Обновить `docs/ru/guide.md` и `docs/en/guide.md`.
