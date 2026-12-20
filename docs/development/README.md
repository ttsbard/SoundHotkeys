# Development / Разработка

[English](#english) · [Русский](#русский)

> SoundHotkeys начиналась как Mega Soundboard, поэтому при первом запуске предусмотрена скрытая миграция профиля (`src-tauri/src/migration.rs`).

## English

### Start here

- [Windows hotkey roadmap](../roadmap/11-unified-hotkeys.md) (Russian).
- [Build, test and package](build.md) — prerequisites, checks, installers and release verification.
- [User guide](../en/guide.md) — how the application is used.
- [Profiles and troubleshooting](../en/profile.md) — the profile layout and support information.

### Repository layout

- `src/` — the TypeScript interface, its elements, dialogs and transport layer.
- `src-tauri/` — the Tauri 2 shell: window and tray lifecycle, IPC commands, profile wiring, autostart, updater and installer integration.
- `crates/` — the Rust workspace:
  - `ms-core` — models, settings, key codes and ports;
  - `ms-library` — profile storage, sound imports, linked-folder watching and soundboard packages;
  - `ms-playback` — group modes, progress and playback state;
  - `ms-audio` — WASAPI output, mixing and decoding;
  - `ms-input` — global hotkeys and push-to-talk;
  - `src-tauri` — the desktop application crate.
- `locales/` — English and Russian interface dictionaries, including the in-app help texts. Change both languages together.
- `scripts/` — build, release and dependency-notice helpers.
- `tests/` — frontend tests run by Vitest; Rust tests live next to the code and run with `cargo test`.
- `docs/` — user documentation in `en/` and `ru/`, and developer documentation here.

### Window lifecycle

The Rust core owns audio, shortcut registration and the tray. Starting in the tray creates no WebView. A taskbar minimize keeps it alive. Sending the window to the tray stops recording, flushes pending edits, saves geometry and destroys the WebView. A show request during teardown is replayed after destruction. Reopening hydrates the renderer from the core.

`windowState.json` stores physical outer coordinates, logical inner size and the maximized flag. Minimized windows retain their last normal bounds. If the saved display is unavailable, the window opens on the primary display.

### Project rules

- The application is Windows x64 only. Hotkeys and audio code are platform-specific.
- A shortcut is one main key with optional modifiers (Ctrl, Alt, Shift or Windows); F12 is reserved for debugging.
- The interface and documentation are bilingual: update English and Russian together, and keep relative links working.
- Keep the committed version identical in `package.json`, `package-lock.json`, `Cargo.toml`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` and the release notes. Builds never replace the version; the release pipeline verifies it with `node scripts/check-release.cjs` as described in the build guide.
- The project is licensed under GPL-3.0-only. Keep [LICENSE](../../LICENSE) and [LICENSES](../../LICENSES/NOTICE.txt) with distributed builds, and refresh [Rust-dependencies.txt](../../LICENSES/Rust-dependencies.txt) with `python scripts/rust-notices.py` after a `Cargo.lock` change.

## Русский

### С чего начать

- [ROADMAP-11 — Унификация горячих клавиш Windows](../roadmap/11-unified-hotkeys.md).
- [Сборка, проверки и упаковка](build.md) — требования, команды, установщики и проверка релиза.
- [Руководство](../ru/guide.md) — как пользоваться приложением.
- [Профиль и решение проблем](../ru/profile.md) — состав профиля и информация для поддержки.

### Устройство репозитория

- `src/` — интерфейс на TypeScript, его элементы, диалоги и транспортный слой.
- `src-tauri/` — оболочка Tauri 2: жизненный цикл окна и трея, IPC-команды, работа с профилем, автозапуск, обновления и установщик.
- `crates/` — рабочее пространство Rust:
  - `ms-core` — модели, настройки, коды клавиш и порты;
  - `ms-library` — хранение профиля, импорт звуков, слежение за связанными папками и пакеты панелей;
  - `ms-playback` — режимы групп, прогресс и состояние воспроизведения;
  - `ms-audio` — вывод WASAPI, микширование и декодирование;
  - `ms-input` — глобальные хоткеи и push-to-talk;
  - `src-tauri` — крейт настольного приложения.
- `locales/` — словари интерфейса на английском и русском, включая тексты встроенной справки. Меняйте оба языка вместе.
- `scripts/` — вспомогательные скрипты сборки, релиза и уведомлений о зависимостях.
- `tests/` — тесты интерфейса на Vitest; тесты Rust лежат рядом с кодом и запускаются через `cargo test`.
- `docs/` — пользовательская документация в `en/` и `ru/` и документация разработчика здесь.

### Жизненный цикл окна

Ядро на Rust управляет звуком, регистрацией сочетаний клавиш и треем. При запуске в трее WebView не создаётся. Сворачивание на панель задач сохраняет WebView в памяти. При уходе в трей приложение останавливает запись сочетания, сохраняет ожидающие изменения и геометрию, затем уничтожает WebView. Если в это время поступит запрос на показ окна, он выполнится после уничтожения. При открытии интерфейс заново получает состояние от ядра.

В `windowState.json` хранятся физические координаты окна, размер клиентской области в логических пикселях и признак развёрнутого окна. Сворачивание сохраняет последние обычные размеры и положение. Если монитор отключён, окно открывается на основном экране.

### Правила проекта

- Приложение работает только в Windows x64. Хоткеи и аудиокод зависят от платформы.
- Сочетание — это одна основная клавиша с необязательными модификаторами (Ctrl, Alt, Shift или Windows); F12 зарезервирована для отладки.
- Интерфейс и документация двуязычны: обновляйте английскую и русскую версии вместе и следите за относительными ссылками.
- Версия должна совпадать в `package.json`, `package-lock.json`, `Cargo.toml`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` и описании релиза. Сборка никогда не подменяет версию; релизный конвейер проверяет её через `node scripts/check-release.cjs`, как описано в руководстве по сборке.
- Проект распространяется по GPL-3.0-only. Сохраняйте [LICENSE](../../LICENSE) и [LICENSES](../../LICENSES/NOTICE.txt) в сборках и обновляйте [Rust-dependencies.txt](../../LICENSES/Rust-dependencies.txt) командой `python scripts/rust-notices.py` после изменения `Cargo.lock`.

### Лицензия

Исходный код и сборки распространяются по [GNU GPL только версии 3](../../LICENSE); уведомления сторонних компонентов и шрифтов — в [LICENSES](../../LICENSES/NOTICE.txt).
