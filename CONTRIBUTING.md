# Contributing to RustRPC

Thanks for helping out. Bug reports, feature ideas, fixes, and doc updates are all welcome. Read [AGENTS.md](AGENTS.md) first: it lists the safety, privacy, and platform rules that changes must keep.

## Report a bug or suggest a feature

- Open an issue on the [Issues page](https://github.com/Co2Noss/rusty-cs2/issues/new).
- For a bug, include the RustRPC version, your Windows version, the steps to reproduce it, and what you expected to happen.
- Do not post API keys, passwords, or personal data. Remove user names, computer names, email addresses, local profile paths, IP addresses, and route details from screenshots and logs before you attach them.
- Report security problems privately through [GitHub security advisories](https://github.com/Co2Noss/rusty-cs2/security/advisories/new) instead of a public issue.

## Development setup

RustRPC targets Windows 10/11 x64 with the MSVC toolchain.

1. Install Rust stable with the `x86_64-pc-windows-msvc` target.
2. Install Visual Studio Build Tools with the **Desktop development with C++** workload and a Windows 10/11 SDK.
3. Clone the repository and build:

   ```powershell
   git clone https://github.com/Co2Noss/rusty-cs2.git
   cd rusty-cs2
   Copy-Item config.example.json config.json
   cargo build --release --locked
   .\target\release\cs2-rpc.exe
   ```

4. Run the checks that cover your change:

   ```powershell
   cargo test --release
   ```

## Pull requests

- Read [AGENTS.md](AGENTS.md) before you change anything. It lists the GSI cfg rules, firewall and NordVPN guardrails, data rules, and code rules.
- Keep each pull request small and focused. Update `README.md` when behavior, commands, config keys, or limits change, and add focused tests for pure logic.
- RustRPC stays local: no telemetry, analytics, background services, auto-update, or network calls beyond the Steam relay list, the NordVPN country list, ICMP pings, localhost GSI, and the local Discord IPC connection.
- Never weaken the GSI rules: `gamestate_integration_rpc.cfg` asks only for the documented blocks, posts to `127.0.0.1` only, and does not request world positions or grenades.
- Website content comes from `README.md` (the **Features** sections and the two About stories), `docs/screenshots/`, and `site/`. Edit site links, captions, and summaries in `site/content.json`. Run `node site/test_readme.mjs` and `node site/build.mjs`, then open `_site/index.html`.
- Do not commit `config.json`, `options.json`, `routes.json`, `presets.json`, `cs2-rpc.exe`, `.env`, logs, raw screenshots, or build output.
- Commit messages should say why the change is needed.

## License

By contributing, you agree that your contributions are licensed under the GNU General Public License v3.0 or later. See [LICENSE](LICENSE).
