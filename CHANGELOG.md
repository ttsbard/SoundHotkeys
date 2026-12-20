# Changelog

## [Unreleased]

## [1.0.2]

### Русский

- **Запись горячих клавиш.** Сочетание запоминается при нажатии основной клавиши. Ctrl, Alt, Shift или Win можно зажать ещё до начала записи.
- **Цифровой блок.** Приложение различает цифры верхнего ряда и NumPad. Если NumPad 1 отправляет End, запись продолжается. Старые назначения End сохраняются.
- **Конфликты.** Если сочетание уже занято, приложение показывает, кому оно назначено, и сохраняет прежнюю привязку. Если Windows отказала в регистрации, после освобождения сочетания можно повторить активацию.
- **Новые назначения.** Для F1–F12 нужен хотя бы один модификатор. Для букв, цифр верхнего ряда, пробела, Tab и Enter нужен Ctrl, Alt или Win. Num Lock назначить нельзя. Эти ограничения не меняют сохранённые сочетания.

### English

- **Shortcut recording.** Shortcuts are captured when you press the main key. You can hold Ctrl, Alt, Shift or Win before recording starts.
- **Numeric keypad.** Top-row digits and keypad digits are distinct. If NumPad 1 sends End, recording continues. Existing End bindings are preserved.
- **Conflicts.** If another action uses a shortcut, the app identifies it and keeps the original binding. If Windows refuses registration, you can retry activation once the shortcut is free.
- **New assignments.** F1–F12 require at least one modifier. Letters, top-row digits, Space, Tab and Enter require Ctrl, Alt or Win. Num Lock cannot be assigned. These rules leave saved shortcuts unchanged.

## [1.0.1]

### Русский

- **Сворачивание окна.** Если параметр `minimizeToTaskbar` не задан в настройках, сворачивание окна теперь по дефолту отправляет его на панель задач.
- **Горячие клавиши с F12.** Разрешены глобальные сочетания клавиш с `F12` и модификаторами (одиночная `F12` по-прежнему зарезервирована), а пропущенные коды клавиш теперь записываются в лог.
- **Интерфейс.** Удалено стартовое окно «Что нового» и связанный с ним IPC-вызов.

### English

- **Window minimizing.** When `minimizeToTaskbar` is omitted from settings, minimizing the window now defaults to the taskbar.
- **F12 hotkeys.** Global shortcuts using `F12` with modifier keys are now allowed (bare `F12` remains reserved), and skipped hotkey codes are logged.
- **UI cleanup.** Removed the startup "What's New" modal and its changelog IPC command.

## [1.0.0]

### Русский

На создание SoundHotkeys нас вдохновил [Mega Soundboard](https://github.com/Tom4nt/Mega-Soundboard). Для первого выпуска мы реализовали ядро приложения на Rust и интерфейс на Tauri 2. К привычному запуску звуков по горячим клавишам добавили группы с сохранением прогресса, синхронизацию панелей с папками и установку обновлений с проверкой подписи.

- **Группы звуков.** Назначьте одну клавишу на несколько записей. Воспроизводите их по порядку или в случайном порядке без повторов внутри цикла. Прогресс сохраняется между запусками.
- **Папки и библиотека.** Свяжите панель с папкой, чтобы обновлять список звуков автоматически. В настройках можно выбрать новое хранилище и перенести записи. Если папка временно недоступна, звуки останутся на панели.
- **Горячие клавиши.** При назначении сочетания приложение показывает конфликты и предлагает их разрешить. Функциональные клавиши работают и при вводе текста.
- **Управление воспроизведением.** Запускайте и останавливайте звук прямо на карточке. Настраивайте громкость основного и дополнительного выходов независимо.
- **Запуск и окно.** Включите автозапуск с Windows и выберите, что происходит при сворачивании и закрытии окна. При возвращении из трея восстанавливаются размер и положение окна.
- **Обновления.** Читайте описание новой версии в приложении и устанавливайте обновления с проверкой подписи, когда для выпуска доступна подпись.

[Руководство](https://github.com/ttsbard/SoundHotkeys/blob/1.0.0/docs/ru/guide.md)

### English

[Mega Soundboard](https://github.com/Tom4nt/Mega-Soundboard) inspired SoundHotkeys. For version 1.0.0, we built the application core in Rust and the interface on Tauri 2. Alongside familiar hotkey playback, we added sound groups that remember their progress, boards that sync with folders, and signature verification for in-app updates.

- **Sound groups.** Assign one shortcut to several clips. Play them in sequence or shuffle them without repeating a clip within a cycle. Progress carries over between sessions.
- **Folders and library.** Link a board to a folder to keep its clips in sync. Choose a new storage folder and move recordings from Settings. Clips stay on the board if a folder becomes temporarily unavailable.
- **Hotkeys.** Resolve conflicting shortcuts while recording a combination. Function keys remain available when typing in a text field.
- **Playback controls.** Play and stop a clip directly on its card. Set separate volume levels for the primary and secondary outputs.
- **Startup and window.** Start with Windows and choose how the window behaves when minimized or closed. Reopening from the tray restores its size and position.
- **Updates.** Read release notes in the app and install updates with signature verification when a signed installer is available.

[User guide](https://github.com/ttsbard/SoundHotkeys/blob/1.0.0/docs/en/guide.md)
