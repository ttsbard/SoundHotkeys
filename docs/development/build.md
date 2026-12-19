# Building SoundHotkeys / Сборка SoundHotkeys

[English](#english) · [Русский](#русский)

## English

### Prerequisites

Install Git, Node.js 22 with npm, stable Rust for the MSVC toolchain via rustup, Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK, and the WebView2 Runtime. Python 3.10+ is needed only to refresh the Rust dependency notices.

```powershell
git clone https://github.com/ttsbard/SoundHotkeys.git
Set-Location SoundHotkeys
npm ci
```

The lockfile pins the same Tauri CLI for local development and CI.

### Run in development

```powershell
npx tauri dev
```

Development builds use your regular [profile](../en/profile.md). Stop the development server with Ctrl+C.

### Checks

Run these commands from the repository root:

```powershell
npm test
npm run build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
node scripts/check-release.cjs
```

One test enumerates physical WASAPI output devices. On a machine with no active Windows render endpoint, skip that test as CI does:

```powershell
cargo test --workspace --locked -- --skip devices::tests::enumerate_and_resolve_output_devices
```

`node scripts/check-release.cjs` verifies that the committed version is the same in `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json` and every Cargo package, that a release tag matches it, and that the `[VERSION]` section of `CHANGELOG.md` matches `docs/releases/<VERSION>.md`. The release pipeline runs it before building; builds never replace the committed version.

### Installer and release build

```powershell
.\scripts\build.ps1
```

The default `-Mode release` builds the release executable and the NSIS installer. `-Mode debug` builds a debug executable without a bundle, and `-Clean` removes `dist` and the target directory first. Release builds pass `--locked` to Cargo.

A local build can keep Cargo's target directory and the Rust toolchain elsewhere: copy `scripts/build.local.example.psd1` to `scripts/build.local.psd1` and set `CargoTargetDir` and/or `RustBinDir`. The same paths are used by `scripts/cargo.ps1`, a wrapper around `cargo` for the checks above.

Default outputs:

- `target/release/SoundHotkeys.exe`
- `target/release/bundle/nsis/SoundHotkeys_<version>_x64-setup.exe`

If `CARGO_TARGET_DIR` is set (or `CargoTargetDir` is in the local configuration), look under that directory instead.

Signed updates need `-UpdaterArtifacts` together with `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` and `TAURI_UPDATER_PUBLIC_KEY` in the environment. The build then produces the installer signature (`.sig`) and embeds the public key; a build without them cannot install updates in the app.

Push `master` first and wait for CI to pass. Tag that exact commit with the numeric version, without a `v` prefix. Push the tag only when ready to publish. The release workflow, `.github/workflows/build.yml`, runs for a tag in the form `MAJOR.MINOR.PATCH`. It waits for CI on the tagged commit, runs `node scripts/check-release.cjs`, builds the installer and publishes a GitHub release whose notes come from the matching CHANGELOG section.

### Dependency notices

After a `Cargo.lock` change, run this from the project root with Python 3.10+ and the MSVC Rust toolchain:

```powershell
python scripts/rust-notices.py
```

Review the diff in [Rust-dependencies.txt](../../LICENSES/Rust-dependencies.txt) before bundling. Check new third-party components for additional terms, especially native binaries and fonts.

### Distribution and license

When distributing builds, include [LICENSE](../../LICENSE) and [LICENSES](../../LICENSES/NOTICE.txt), and provide the corresponding source under [GPL-3.0-only](../../LICENSE).

## Русский

### Требования

Установите Git, Node.js 22 с npm, стабильный Rust для MSVC через rustup, Visual Studio Build Tools с компонентом **C++ для настольных приложений** и Windows SDK, а также WebView2 Runtime. Python 3.10+ нужен только для обновления уведомлений о зависимостях Rust.

```powershell
git clone https://github.com/ttsbard/SoundHotkeys.git
Set-Location SoundHotkeys
npm ci
```

В lock-файле закреплена общая версия Tauri CLI для локальной разработки и CI.

### Запуск в режиме разработки

```powershell
npx tauri dev
```

Режим разработки использует обычный [профиль](../ru/profile.md). Остановите сервер разработки сочетанием Ctrl+C.

### Проверки

Выполните в корне проекта:

```powershell
npm test
npm run build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
node scripts/check-release.cjs
```

Один тест перечисляет физические устройства вывода WASAPI. На машине без активного устройства вывода Windows пропустите его так же, как CI:

```powershell
cargo test --workspace --locked -- --skip devices::tests::enumerate_and_resolve_output_devices
```

`node scripts/check-release.cjs` проверяет, что зафиксированная версия совпадает в `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json` и во всех пакетах Cargo, что тег релиза соответствует этой версии, а раздел `[VERSION]` в `CHANGELOG.md` совпадает с `docs/releases/<VERSION>.md`. Релизный конвейер запускает эту проверку перед сборкой; сборка никогда не подменяет зафиксированную версию.

### Установщик и релизная сборка

```powershell
.\scripts\build.ps1
```

Режим по умолчанию `-Mode release` собирает релизный исполняемый файл и установщик NSIS. `-Mode debug` собирает отладочный исполняемый файл без установщика, а `-Clean` сначала удаляет `dist` и каталог сборки. Релизные сборки передают Cargo флаг `--locked`.

Локальная сборка может держать каталог сборки Cargo и набор инструментов Rust в другом месте: скопируйте `scripts/build.local.example.psd1` в `scripts/build.local.psd1` и задайте `CargoTargetDir` и/или `RustBinDir`. Эти же пути использует `scripts/cargo.ps1` — обёртка над `cargo` для проверок выше.

Файлы по умолчанию:

- `target/release/SoundHotkeys.exe`
- `target/release/bundle/nsis/SoundHotkeys_<version>_x64-setup.exe`

Если задан `CARGO_TARGET_DIR` (или `CargoTargetDir` в локальной конфигурации), ищите их там.

Для подписанных обновлений нужны ключ `-UpdaterArtifacts` и переменные окружения `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` и `TAURI_UPDATER_PUBLIC_KEY`. Тогда сборка создаёт подпись установщика (`.sig`) и встраивает открытый ключ; сборка без них не может устанавливать обновления в приложении.

Сначала отправьте `master` и дождитесь успешного CI. Поставьте числовой тег без префикса `v` на проверенный коммит. Отправка тега запускает публикацию. Релизный workflow `.github/workflows/build.yml` запускается для тега вида `MAJOR.MINOR.PATCH`. Он дожидается CI на помеченном коммите, запускает `node scripts/check-release.cjs`, собирает установщик и публикует релиз на GitHub с описанием из соответствующего раздела CHANGELOG.

### Уведомления о зависимостях

После изменения `Cargo.lock` выполните в корне проекта с Python 3.10+ и Rust MSVC:

```powershell
python scripts/rust-notices.py
```

Перед сборкой проверьте изменения в [Rust-dependencies.txt](../../LICENSES/Rust-dependencies.txt). Отдельно проверяйте условия распространения новых сторонних компонентов, особенно готовых бинарных файлов и шрифтов.

### Распространение и лицензия

При распространении сборок сохраняйте [LICENSE](../../LICENSE) и [LICENSES](../../LICENSES/NOTICE.txt) и предоставляйте соответствующие исходники по [GPL-3.0-only](../../LICENSE).
