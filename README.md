# SoundHotkeys

**Play sounds with global hotkeys on Windows.** · **Запускайте звуки горячими клавишами в Windows.**

[English](#english) · [На русском](#русский) · [Issues](https://github.com/ttsbard/SoundHotkeys/issues)

![SoundHotkeys with demo clips and groups / Панель с примерами звуков и групп](docs/images/soundhotkeys-shortcuts.png)

## English

Assign a shortcut to a clip or a whole group. Minimize SoundHotkeys to the tray and trigger sounds while your game, voice chat or streaming software has focus.

- **One shortcut, several takes.** Play a group in order, at random, without repeats in a cycle, from its first entry, or all at once. Group progress is saved between sessions.
- **Two outputs.** Monitor clips in headphones and send a second copy to a virtual audio cable. Adjust each volume separately.
- **Local library.** Add MP3, WAV and OGG files by copying or moving them, drag files onto the window, and organize them into boards and groups. Duplicate, move or delete clips without removing the audio files from disk.
- **Linked folders.** Link a soundboard to a folder so that files added to or removed from it update the board. Choose where imported sounds live and move them to another folder with a progress dialog.
- **Work in the background.** Start with Windows, keep the window in the tray, remember its position and size, and check for signed updates in the app.

### Why SoundHotkeys & Comparison

SoundHotkeys focuses on three things that set it apart from other open-source soundboards:

1. **First-class sound groups.** Bind a single hotkey to a whole group of takes with 5 playback modes (in order, random, no repeats in a cycle, from first, all at once), nested groups, persistent progress across sessions, and busy-group skipping — combined with folder-linked boards that stay in sync with disk.
2. **Minimalist interface.** A clean, distraction-free card layout without dense tables, inspectors, or built-in audio editors.
3. **Full Windows release.** Ships as an NSIS installer with signed in-app updates, rather than a portable zip or source-only build.

| Project | Stack & License | Release | Interface | Groups / One-Key Multi-Clip | Folder Sync |
| --- | --- | --- | --- | --- | --- |
| **SoundHotkeys 2.0.0** | Rust, Tauri 2 · GPL-3.0 | NSIS installer + signed updates | Minimalist cards & boards | **5 modes**, nested groups, saved cycle progress, skip busy | Auto-sync with linked folders |
| [SoundDeck](https://github.com/Mantuoum/SoundDeck) | Rust, `egui`, WASAPI · MIT | Portable `.zip` | Dense utility UI | Bins (random without immediate repeat only) | No (JSON backup) |
| [RustPad](https://github.com/Atripov/rustpad) | Rust, `egui`, `cpal` · MIT | Source-only (alpha) | Soundpad-style table & editors | `.spl` categories (random via pipe/CLI) | No (`.spl` import) |
| [Voxpad](https://github.com/L-at-nnes/Voxpad) | Rust, Slint, `cpal` · GPL-3.0 | Portable `.zip` | Dense native UI (rail, inspector) | Tags & *Play all* for whole board | Manual folder rescan |
| [Soundux](https://github.com/Soundux/Soundux) | C++, WebView · GPL-3.0 | Installer / portable (rewrite in progress) | Classic WebView tabs | Folder tabs only | Load from folders |

> **Global hotkeys note:** Unlike hook-based tools (`WH_KEYBOARD_LL`), SoundHotkeys uses Windows `RegisterHotKey` so shortcuts do not leak into chats or editors; key pass-through is not currently planned as there is no practical need for it yet.

### Get started

Download the x64 installer from [the latest release](https://github.com/ttsbard/SoundHotkeys/releases/latest). Open a board, add a clip, then click its name to assign a hotkey.

[User guide](docs/en/guide.md) · [Profiles and troubleshooting](docs/en/profile.md) · [Build from source](docs/development/build.md)

### Credits and license

[Mega Soundboard](https://github.com/Tom4nt/Mega-Soundboard) by Tom4nt inspired SoundHotkeys and served as a reference for its interface and playback controls. We adapted parts of the interface and visual assets under the [MIT license](LICENSES/Mega-Soundboard-0.8-MIT.txt).

SoundHotkeys is licensed under [GNU GPL v3 only](LICENSE). Third-party notices and font credits are in [LICENSES](LICENSES/NOTICE.txt).

## Русский

Назначьте сочетание клавиш на один звук или целую группу. Сверните SoundHotkeys в трей и запускайте звуки прямо из игры, голосового чата или программы для стриминга.

- **Одна клавиша для нескольких записей.** Запускайте группу по порядку, случайно, без повторов за цикл, с первой записи или все записи вместе. Прогресс групп сохраняется между запусками.
- **Два аудиовыхода.** Слушайте запись в наушниках и одновременно отправляйте её в виртуальный аудиокабель. Громкость каждого выхода регулируется отдельно.
- **Локальная библиотека.** Добавляйте MP3, WAV и OGG копированием или перемещением, перетаскивайте файлы в окно и собирайте их в панели и группы. Звуки можно дублировать, перемещать и удалять из приложения. Аудиофайлы на диске при этом остаются.
- **Связанные папки.** Свяжите панель с папкой, и её содержимое будет обновляться автоматически. В настройках можно выбрать другое место для хранения импортированных записей и перенести туда файлы.
- **Работа в фоне.** Запускайте приложение вместе с Windows, держите окно в трее, сохраняйте его положение и размер и проверяйте подписанные обновления прямо в приложении.

### Ключевая особенность и сравнение с аналогами

Главное отличие SoundHotkeys — сочетание **продуманных групп звуков**, **минималистичного интерфейса** и **полноценного релиза**:

1. **Группы как полноценная единица воспроизведения.** Одна горячая клавиша запускает серию дублей в одном из 5 режимов (по порядку, случайно, без повторов за цикл, с первой записи или все вместе), с поддержкой вложенных групп, сохранением прогресса между сессиями и пропуском занятой группы — в паре с автосинхронизацией панелей с папками на диске.
2. **Минималистичный интерфейс.** Чистые панели и карточки без перегруженных таблиц, инспекторов и встроенных аудиоредакторов.
3. **Полноценный релиз для Windows.** Установщик NSIS и проверка обновлений с подписью вместо сборки из исходников или только portable-архива.

| Проект | Стек и лицензия | Релиз | Интерфейс | Группы / 1 клавиша на серию | Связь с папками |
| --- | --- | --- | --- | --- | --- |
| **SoundHotkeys 2.0.0** | Rust, Tauri 2 · GPL-3.0 | NSIS-установщик + обновления с подписью | Минималистичные панели и карточки | **5 режимов**, вложенность, сохранение прогресса, пропуск занятой | Автосинхронизация с папками |
| [SoundDeck](https://github.com/Mantuoum/SoundDeck) | Rust, `egui`, WASAPI · MIT | Портативный `.zip` | Плотный утилитарный (`egui`) | Bins (только случайный выбор без повтора подряд) | Нет (JSON-бэкап) |
| [RustPad](https://github.com/Atripov/rustpad) | Rust, `egui`, `cpal` · MIT | Только из исходников (alpha) | Клон Soundpad (таблицы, редакторы) | Категории `.spl` (случайный запуск через pipe/CLI) | Нет (импорт `.spl`) |
| [Voxpad](https://github.com/L-at-nnes/Voxpad) | Rust, Slint, `cpal` · GPL-3.0 | Портативный `.zip` | Плотный нативный (рельса, инспектор) | Теги и *Play all* для всей доски | Ручное пересканирование |
| [Soundux](https://github.com/Soundux/Soundux) | C++, WebView · GPL-3.0 | Установщик / portable (в переработке) | Классические вкладки WebView | Только вкладки по папкам | Загрузка из папок |

> **О горячих клавишах:** В отличие от аналогов на низкоуровневых хуках (`WH_KEYBOARD_LL`), SoundHotkeys использует системный `RegisterHotKey` — сочетания не печатают лишние символы в чатах и редакторах и не зависят от глобальных хуков; сквозная передача нажатий дальше пока не планируется, так как необходимости в ней на данном этапе не видно.

### С чего начать

Скачайте установщик для Windows x64 из [последнего выпуска](https://github.com/ttsbard/SoundHotkeys/releases/latest). Откройте панель, добавьте звук и нажмите на его название, чтобы назначить горячую клавишу.

[Руководство](docs/ru/guide.md) · [Профиль и решение проблем](docs/ru/profile.md) · [Сборка из исходников](docs/development/build.md)

### Благодарности и лицензия

[Mega Soundboard](https://github.com/Tom4nt/Mega-Soundboard) от Tom4nt вдохновил нас на создание SoundHotkeys и послужил примером при разработке интерфейса и управления воспроизведением. Часть интерфейса и графических ресурсов мы адаптировали по [лицензии MIT](LICENSES/Mega-Soundboard-0.8-MIT.txt).

SoundHotkeys распространяется по [GNU GPL только версии 3](LICENSE). Уведомления сторонних компонентов и сведения о шрифтах — в [LICENSES](LICENSES/NOTICE.txt).
