# Configuration

- Global configuration: `~/.shucked.toml` or `~/.config/shucked.toml`
- Per-project configuration `.shucked.toml` in the repo root

```toml
[lint]
extend-select = ["S"]                          
ignore = ["C003"]
per-file-ignores = { "vendor/**" = ["ALL"] }

[per-file-shell]
"scripts/bash/**" = "bash"
"dot_z*" = "zsh"

[check]
embedded = true

[format]
indent-style = "space"
indent-width = 2
binary-next-line = true
final-newline = false
exclude = ["generated/**"]
```