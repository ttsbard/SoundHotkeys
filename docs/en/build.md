# Build on Windows x64

[User guide](guide.md) · [На русском](../ru/build.md)

Install Git, Node.js 22.12+ with npm, stable Rust MSVC via rustup, Visual Studio Build Tools with Desktop development with C++ and the Windows SDK, and the WebView2 Runtime.

## First run

Run these commands in PowerShell. Skip cargo install if you already have Tauri CLI 2. Development builds use your regular [profile](profile.md).

```powershell
git clone https://github.com/ttsbard/SoundHotkeys.git
Set-Location SoundHotkeys
npm ci
cargo install tauri-cli --version "^2" --locked
cargo tauri dev
```

## Checks and installer

Stop the development server with Ctrl + C. Run these commands from the repository root.

```powershell
npm test
npm run build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo tauri build --bundles nsis
```

The default outputs are **target/release/SoundHotkeys.exe** and **target/release/bundle/nsis/**. If you set CARGO_TARGET_DIR, look for release there instead. When distributing builds, include LICENSE and LICENSES and provide corresponding source under [GPL-3.0-only](../../LICENSE).

## Updating dependency notices

After a Cargo.lock change, run `python scripts/rust-notices.py` from the project root with Python 3.10+ and the MSVC Rust toolchain. Review the diff in [Rust-dependencies.txt](../../LICENSES/Rust-dependencies.txt) before bundling. Check new third-party components for additional terms, especially native binaries and fonts.
