<p align="center">
  <img src="assets/banner.png" alt="Shucked" width="100%" />
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-ff6b4a.svg" alt="MIT License" /></a>
  <img src="https://img.shields.io/badge/built%20with-Rust-2dd4bf.svg?logo=rust&logoColor=white" alt="Built with Rust" />
  <img src="https://img.shields.io/badge/lint%20rules-320%2B-7aa2f7.svg" alt="320+ lint rules" />
  <img src="https://img.shields.io/badge/shells-bash%20%7C%20zsh%20%7C%20sh%20%7C%20mksh%20%7C%20fish-9fb4cf.svg" alt="Bash, Zsh, sh, mksh, and Fish" />
</p>

<p align="center">
  <strong>Shucked</strong> is an extensive, blazing-fast shell linter, formatter, and LSP. And can offer rich editor intelligence for Bash, Zsh, POSIX sh, mksh, and Fish.
</p>

<p align="center">
  <a href="#features"><strong>Features</strong></a> --
  <a href="#demo"><strong>Demo</strong></a> --
  <a href="#installation"><strong>Installation</strong></a> --
  <a href="https://marketplace.visualstudio.com/items?itemName=fredrir.shucked"><strong>Visual Studio Code</strong></a>
</p>

## Features


- **Builtin:** linting, completions and language-server
- **[Vscode](https://marketplace.visualstudio.com/items?itemName=fredrir.shucked)** extension
- **Hover** to see definitions, call sites and search paths
- **Go to definition / declaration / implementation** and **Find References**
- **Rename** document and workspace symbols.
- **Semantic highlighting** for commands, aliases, options
- **320+** rules, **150 auto-fixable**
- **Refactorings**, folding, inlay hints, selection range, and document links.
- **Shell-aware** configurable interpreting
- **+++**

## Demo

<p align="center">
  <a href="assets/demo-cli.gif"><img src="assets/demo-cli.gif" alt="Shucked lints a shell script, auto-fixes four issues, and re-checks cleanly." width="820" /></a>
</p>

## Installation

**Homebrew** (macOS & Linux)

```sh
brew install fredrir/tap/shucked
```

**Install script** (macOS & Linux)

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/fredrir/shucked/releases/latest/download/shucked-installer.sh | sh
```

**PowerShell** (Windows)

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/fredrir/shucked/releases/latest/download/shucked-installer.ps1 | iex"
```

**From Source**

```sh
git clone https://github.com/fredrir/shucked.git
cd shucked
cargo install --locked --path crates/shucked-cli
```

### VS Code

- **Version:** 0.0.11
- **Publisher:** fredrir
- [VS Marketplace Link](https://marketplace.visualstudio.com/items?itemName=fredrir.shucked)

## VS Code and editors

<p align="center">
  <img src="assets/editor-diagnostics.png" alt="Shucked for VS Code showing diagnostics and the Problems panel." width="100%" />
</p>

<p align="center"><em>Diagnostics, quick fixes, and execution-context awareness in the bundled language server.</em></p>

## Configuration

[config.md](./docs/config.md) for configuration guide

## Rule-prefixes

[rules.md](./docs/rules.md) for the rule-prefixes


## Contributing

Contributions are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) for more info.

## Acknowledgements

Thanks to the open-source communities that inspired and enabled this project:

- **[shuck](https://github.com/ewhauser/shuck)** - this project started as a small fork of shuck to add support for vscode, and have later evolved to diverge from the awesome OG repo.
- **[bashkit](https://github.com/everruns/bashkit)** — shucked-parser began from its bash lexer and parser and has since evolved substantially for linting needs.
- **[Ruff](https://github.com/astral-sh/ruff)** — inspiration for linter architecture, caching, rule organization, and diagnostic output.
- **[ShellCheck](https://github.com/koalaman/shellcheck)** — the original inspiration for shell script analysis and the standard that set the bar.
- **[gbash](https://github.com/fredrir/gbash)** — lessons carried forward from an earlier shell project.


## License

[MIT License](LICENSE)