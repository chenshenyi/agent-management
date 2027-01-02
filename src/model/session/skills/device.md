# Simulators and emulators

Each worktree has its own device, so two versions of an app never overwrite each other. Do not start, install on or shut down devices with `xcrun simctl`, `adb` or `emulator` yourself.

Every command here starts with `{CLI}` (`…` below). Write that path exactly, and run it in this session's working folder. Add `--platform ios` or `--platform android` when the project has both.

1. `… device list`, then `… device boot` starts the device of this worktree
2. Build the app with the project's own tools (heavy builds through the `heavy` skill)
3. `… device install <path to .app or .apk>`, then `… device launch <bundle id or package name>`; `… device open <url>` opens a link
4. `… device screenshot` prints the path of a PNG. Look at it with the Read tool and check that it shows what you meant
5. To ask the user to accept it (the `acceptance` skill), use `acceptance:ios` or `acceptance:android` with `--attach <screenshot>` and `--target <bundle id, package name or link>`: that is what “Open on the device” on the card starts

## Rules

- If a tool or a device is missing, say which. Do not install Xcode, the Android SDK, simulator images or other tools.
- Do not take over or shut down a device you did not start; `… device shutdown` only stops what was started here.
- No passwords, keys or personal data in screenshots.
