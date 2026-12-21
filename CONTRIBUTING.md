# Contributing to Ferrite

Thanks for helping improve Ferrite. Bug reports, feature ideas, fixes, and documentation updates are all welcome.

## Report a bug or suggest a feature

- Open an issue on the [Issues page](https://github.com/Co2Noss/Ferrite/issues/new).
- For a bug, include the Ferrite version (shown at the bottom of the sidebar), your Windows version and build, the steps to reproduce the problem, and what you expected to happen.
- Do not post API keys, passwords, or personal data. Remove user names, computer names, email addresses, local profile paths, IP addresses, serial numbers, and app lists from screenshots and logs before you attach them.
- Report security problems privately through [GitHub security advisories](https://github.com/Co2Noss/Ferrite/security/advisories/new) instead of a public issue.

## Development setup

Ferrite targets Windows 11 x64 with the MSVC toolchain. Windows 10 22H2 is best-effort.

1. Install Rust stable 1.80 or newer with the `x86_64-pc-windows-msvc` target.
2. Install the Visual Studio 2022 Build Tools with the **Desktop development with C++** workload and a Windows 10/11 SDK.
3. Clone the repository and build:

   ```powershell
   git clone https://github.com/Co2Noss/Ferrite.git
   cd Ferrite
   cargo build --release
   .\target\release\ferrite.exe
   ```

4. Run the checks that cover your change:

   ```powershell
   cargo test
   cargo clippy --all-targets
   ```

On Linux or macOS, only the platform-independent modules and their unit tests build. The Windows-only modules are gated with `#[cfg(windows)]`.

## Pull requests

- Read [AGENTS.md](AGENTS.md) first. It lists the safety, privacy, and platform rules that changes must keep.
- Keep each pull request small and focused. Update `README.md` when behavior, commands, or limits change, and add focused tests for pure logic.
- Ferrite must stay local: no telemetry, analytics, background services, auto-update, or network calls beyond VirusTotal hash lookups and the user-started Cloudflare speed test. Cleanup and uninstaller rules are strict; do not weaken them.
- Website content is built from `README.md`, `docs/screenshots/`, and `site/`. Put sanitized screenshots in `docs/screenshots/`, sanitized demo GIFs or videos in `site/media/`, and edit site links, captions, and summaries in `site/content.json`. Preview the site with `node site/build.mjs` and open `_site/index.html`.
- Commit messages should say why the change is needed. Keep commits and files free of tool or vendor credit footers.
- Do not include personal PC data, API keys, logs, reports, raw screenshots, or build output in a commit.

## Support the project

Ferrite is free software under the GPL-3.0-or-later. If you want to support development without writing code, you can [sponsor the project on GitHub](https://github.com/sponsors/Co2Noss), star the repository, or share Ferrite with someone who maintains Windows PCs.

## License

By contributing, you agree that your contributions are licensed under the GNU General Public License v3.0 or later. See [LICENSE](LICENSE).
