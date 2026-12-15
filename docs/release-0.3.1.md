# Top Frame Detect 0.3.1

Top Frame Detect now updates itself from GitHub releases.

- **macOS.** The menu bar app checks once a day. When a newer release is available, it downloads the release and verifies its SHA-256 checksum. It then replaces the app in place and relaunches.
- **Windows and Linux.** The Workbench checks once a day while it runs, installs the update in place, and asks for a restart.
- Turn this off in **Workbench → Settings → Install updates from GitHub automatically**. Run `topframe-detect --update` to check by hand.

The update check is the only network request the app makes. It contacts github.com only.

Installing 0.3.1 by hand is the last manual update. Later releases arrive automatically.
