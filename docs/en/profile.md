# Profiles, backup and troubleshooting

[User guide](guide.md) · [На русском](../ru/profile.md)

## Where the profile is

Press Win + R and enter `%APPDATA%\SoundHotkeys`.

| Item | What it is |
| --- | --- |
| `settings.json` | Settings: output devices, hotkeys, language, theme, zoom, window behavior, update schedule and the sounds folder. |
| `soundboards.json` | Soundboards, groups, sounds, their shortcuts and volumes. |
| `playbackState.json` | Saved progress of sound groups, such as the position in a Sequence or Shuffle cycle. |
| `windowState.json` | The window's position, size and maximized state. |
| `sounds\` | The default folder for imported sounds. |
| `logs\SoundHotkeys.log` | The diagnostic log. |

The sounds folder can be moved in **Settings → Folders**; `sounds` is the default folder inside the profile. The linked folder of a soundboard is a separate folder elsewhere and is not part of the profile.

## Backup

Quit SoundHotkeys first — with the **Quit** button, the close command in the tray menu or Alt+F4 — and copy the whole `%APPDATA%\SoundHotkeys` folder. If the sounds folder has been moved elsewhere, copy that folder too. A linked folder and audio files placed outside the sounds folder are not duplicated by the application, so copy them separately as well.

To restore a backup, quit the application, replace the profile folder and the external sounds folders with their copies, and start SoundHotkeys again.

## Common problems

| Symptom | What to check |
| --- | --- |
| The window has disappeared but the application is still running | It is hidden in the tray. Click the tray icon or choose the show command in its menu. The close command in the tray menu, the **Quit** button and Alt+F4 end the application. |
| Clicking works but the shortcut does nothing | Enable **Quick Settings → Keybinds**. If **Process keybinds only on key release** is on, release one key in the shortcut. If the shortcut is unavailable, close any other app that may use it and retry activation. For F12, try another key. |
| A sound cannot be added to a board | The board is linked to a folder. Add the file to that folder instead, or clear **Linked folder** in the board editor if the board should stop mirroring it. |
| Only you hear the clip | Check the secondary output, its volume and the chat app's input device. |
| Saving stays disabled after a warning about the profile backup | Quit, copy your profile, check write permissions and inspect the reported path. Rename any conflicting item and restart. |

When [reporting an issue](https://github.com/ttsbard/SoundHotkeys/issues/new), include Windows and app versions, steps and expected results. The log is at `%APPDATA%\SoundHotkeys\logs\SoundHotkeys.log`. Redact private paths before sharing an excerpt.
