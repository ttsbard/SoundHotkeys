# Сборка в Windows x64

[Руководство](guide.md) · [English](../en/build.md)

Установите Git, Node.js 22.12+ с npm, стабильный Rust для MSVC через rustup, Visual Studio Build Tools с компонентами C++ для настольных приложений и Windows SDK, а также WebView2 Runtime.

## Первый запуск

В PowerShell выполните команды ниже. Строку cargo install можно пропустить, если Tauri CLI 2 уже установлен. Режим разработки использует обычный [профиль](profile.md).

```powershell
git clone https://github.com/ttsbard/SoundHotkeys.git
Set-Location SoundHotkeys
npm ci
cargo install tauri-cli --version "^2" --locked
cargo tauri dev
```

## Проверка и установщик

Остановите режим разработки сочетанием Ctrl + C. Выполните в корне проекта следующие команды.

```powershell
npm test
npm run build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo tauri build --bundles nsis
```

При стандартных настройках файлы находятся в **target/release/SoundHotkeys.exe** и **target/release/bundle/nsis/**. Если задан CARGO_TARGET_DIR, ищите каталог release там. При распространении сборок сохраняйте LICENSE и LICENSES и предоставляйте соответствующие исходники по [GPL-3.0-only](../../LICENSE).

## Обновление сведений о зависимостях

После изменения Cargo.lock выполните `python scripts/rust-notices.py` в корне проекта с Python 3.10+ и Rust MSVC. Перед сборкой проверьте изменения в [Rust-dependencies.txt](../../LICENSES/Rust-dependencies.txt). Отдельно проверяйте условия распространения новых сторонних компонентов, особенно готовых бинарных файлов и шрифтов.
