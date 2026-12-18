# Profiles, imports and troubleshooting

[User guide](guide.md) · [На русском](../ru/profile.md)

## SoundHotkeys profile

Press Win + R and enter `%APPDATA%\SoundHotkeys`. Preferences are stored in `settings.json`, boards in `soundboards.json` and group progress in `PlaybackState.json`.

If the SoundHotkeys folder does not exist, the app automatically copies any legacy profile it finds, including the `Sounds` folder. The original files stay in place. To make a backup, quit the app and save the profile folder along with any external audio files referenced by the library.

## SoundHotkeys profile

Press Win + R and enter `%APPDATA%\SoundHotkeys`. Preferences are stored in `settings.json`, boards in `soundboards.json` and group progress in `PlaybackState.json`.

If the SoundHotkeys folder does not exist, the app automatically copies any legacy profile it finds, including the `Sounds` folder. The original files stay in place. To make a backup, quit the app and save the profile folder along with any external audio files referenced by the library.

## Common problems

| Symptom | What to check |
| --- | --- |
| Clicking works but the shortcut does nothing | Enable **Quick settings → Keybinds**. If processing on release is enabled, release all keys. Try a combination your game does not use. |
| Only you hear the clip | Check the secondary output, its volume and the chat app’s input device. |
| Saving is disabled after a backup warning | Quit, copy your profile, check write permissions and inspect the reported path. Rename any conflicting item and restart. |

When [reporting an issue](https://github.com/ttsbard/SoundHotkeys/issues/new), include Windows and app versions, steps and expected results. The log is at `%APPDATA%\SoundHotkeys\logs\soundHotkeys.log`. Redact private paths before sharing an excerpt.
