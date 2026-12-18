# 09. Обновления приложения и подпись релизов

[К плану](README.md) · [О программе](04-about.md)

Перенос системы проверки версий, подписи релизов и внутриприложенного обновления из `app-tts-v2` (`d:\RustProjects\app-tts-v2`) в `SoundHotkeys`.

## Архитектурные решения

1. **Единый источник релизов**: GitHub Releases репозитория `ttsbard/SoundHotkeys` (`/repos/ttsbard/SoundHotkeys/releases/latest`).
2. **Скачивание в системный `temp`**: отдельной папки для установщиков нет — `.exe` и `.sig` скачиваются во временный файл в `std::env::temp_dir()` с очисткой при отмене или ошибке.
3. **Проверка подписи**: `minisign-verify` по публичному ключу `TAURI_UPDATER_PUBLIC_KEY` (встраивается при сборке) перед запуском NSIS-установщика.
4. **UI-точки**:
   - **Бабл** `.update-bubble` в правом верхнем углу под тайтлбаром (`Доступна версия X.Y.Z` + `Подробнее` + `×`).
   - **Модальное окно «О программе»** (`MSModal`): версия, проверка вручную, время последней проверки, статус/ошибка, карточка нового релиза с release notes, «На GitHub» и кнопка «Обновить».
   - **Отдельная модалка скачивания/установки** (`UpdateInstallModal`): этапы, прогресс-бар, размер, кнопка «Отмена» (блокируется после проверки подписи) и «Повторить» при ошибке.
   - **Настройки (`settingsForm.ts`)**: отдельный раздел «Обновления» с двумя переключателями («Проверять при запуске», «Проверять периодически») и интервалом в днях.

## План работ

### Этап 1. Сборка, версионирование и подпись в GitHub

- [x] Перенести release workflow в `.github/workflows/build.yml` (триггер по тегу `MAJOR.MINOR.PATCH`, ожидание CI, сборка Windows NSIS с `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, `TAURI_UPDATER_PUBLIC_KEY`, публикация `.exe` и `*-setup.exe.sig`).
- [x] Поддержать флаг `-UpdaterArtifacts` в `scripts/build.ps1` и скрипты `scripts/set-version.cjs` / извлечение release notes из `CHANGELOG.md` (по образцу `app-tts-v2`).

### Этап 2. Backend (Rust): проверка версий, расписание и установка из `temp`

- [x] Добавить зависимости (`reqwest`, `minisign-verify`, `semver`, `chrono`, `tokio-util` при необходимости) в `src-tauri/Cargo.toml`.
- [x] Перенести модуль `updates` (`mod.rs`, `state.rs`, `artifacts.rs`, `install.rs`, `launch.rs`) в `src-tauri/src/updates/`, адаптировав под `ttsbard/SoundHotkeys` и скачивание в `std::env::temp_dir()`.
- [x] Добавить поля автопроверки (`startupCheckEnabled`, `periodicCheckEnabled`, `checkIntervalDays`) в настройки/профиль и сохранение состояния последней проверки в `updates/state.json`.
- [x] Добавить Tauri-команды и события (`updates_get_status`, `updates_check_now`, `updates_set_schedule`, `updates_install_start`, `updates_install_cancel`, события статуса и прогресса) и подключить фоновый планировщик при старте.

### Этап 3. Frontend: настройки, бабл, «О программе» и модалка установки

- [x] Добавить транспорт/IPC-обёртки для команд и событий обновлений (`src/transport/`, `src/shared/`).
- [x] Добавить раздел «Обновления» в `src/renderer/settingsForm.ts` (две галочки + выбор интервала в днях).
- [x] Добавить бабл `.update-bubble` под тайтлбаром (`index.html` + стили + логика показа/скрытия; клик «Подробнее» открывает «О программе»).
- [x] Обновить `MSModal` (`src/renderer/modals/msModal.ts` и `src/res/css/Modal.css`): блок статуса проверки, release notes, «На GitHub», кнопка «Обновить».
- [x] Реализовать модалку прогресса установки (`UpdateInstallModal`) в стиле `Modal.css`.
- [x] Обновить `locales/ru.json`, `locales/en.json`, `docs/ru/guide.md` и `docs/en/guide.md`.

### Этап 4. Тесты и приёмка

- [x] Rust: `.\scripts\cargo.ps1 test` (SemVer, парсинг/санитизация notes, артефакты, состояние, проверка подписи).
- [x] Frontend: `npm test` и `npm run build` (тесты бабла, `MSModal`, настроек обновлений и модалки установки).
- [ ] Проверить полный цикл: сборка с ключами, обнаружение релиза, скачивание в `temp`, верификация `.sig`, запуск NSIS-установщика.
