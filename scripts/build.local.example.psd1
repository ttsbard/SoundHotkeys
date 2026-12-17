# build.local.example.psd1 — пример локальной конфигурации сборки.
#
# Скопируйте этот файл в scripts/build.local.psd1 и отредактируйте
# под свою машину. scripts/build.local.psd1 игнорируется Git.
#
# Все ключи опциональны. Допустимые ключи: CargoTargetDir, RustBinDir.
# %NAME% в путях заменяется на значение переменной окружения.

@{
    # Альтернативная директория Cargo target (по умолчанию target/).
    # Внешние target-директории требуют файла-маркера .ms-build-target
    # перед очисткой (-Clean).
    CargoTargetDir = '%USERPROFILE%\cargo-target\soundhotkeys'

    # Дополнительный каталог с Rust toolchain (имеет приоритет выше PATH).
    # Раскомментируйте, если нужно явно указать rustup bin.
    # RustBinDir = '%USERPROFILE%\.cargo\bin'
}
