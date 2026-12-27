![Shucked](images/banner.png)

<p align="center">
  <strong>Shucked</strong> is an extensive, blazing-fast shell linter, formatter, and LSP. And can offer rich editor intelligence for Bash, Zsh, POSIX sh, mksh, and Fish.
</p>

<p align="center">
<a href="https://github.com/fredrir/shucked"><strong>Repository</strong></a> --
<a href="./LICENSE"><strong>MIT License</strong></a> --
  <a href="#features"><strong>Features</strong></a> --
  <a href="#demo"><strong>Demo</strong></a> --
  <a href="#configuration"><strong>Configuration</strong></a> --
</p>

## Commands

- **Select Execution Context** 
- **Show Execution Context Details**
- **Refresh Environment**
- **Create Shell Terminal** / **Attach Shell Terminal**
- **Capture Execution Target** / **Compare Execution Targets**
- **Restart Language Server** / **Show Language Server Logs** / **Show Version** 
- **Clear History Suggestions** 

## Features

- **Hover** to see definitions, call sites and search paths
- **Go to definition / declaration / implementation** and **Find References**
- **Rename** document and workspace symbols.
- **Semantic highlighting** for commands, aliases, options
- **Refactorings**, folding, inlay hints, selection range, and document links.
- **Shell-aware** configurable interpreting
- **320+** rules, **150 auto-fixable**

## Demo

![Shucked diagnostics and Problems panel in VS Code](images/editor-diagnostics.png)

![Animated completion demo in VS Code](images/demo-editor.gif)

As you type, Shucked suggests:

- Commands on path in your actual shell
- Relative paths
- Flags, subcommands, and option values
- Shell keywords, builtins, shell options, and runtime-provided variables.

## Configuration

| Setting | Default | Purpose |
| --- | --- | --- |
| `shucked.lint.enable` | `true` | Enable background lint diagnostics. |
| `shucked.lint.showSyntaxErrors` | `true` | Show syntax errors in the editor and Problems panel. |
| `shucked.format.enable` | `true` | Enable shell script formatting. |
| `shucked.format.finalNewline` | `false` | Ensure formatted files end with a trailing newline; when disabled, trailing newlines are removed. |
| `shucked.fixAll.enable` | `true` | Enable the fix-all code action and on-save action. |
| `shucked.unsafeFixes.enable` | `false` | Offer fixes that merit manual review. |
| `shucked.inlayHints.enable` | `true` | Show inline hints such as `: export` and `: default`. |
| `shucked.environment.policy` | `workspace` | Choose `workspace`, `login-shell`, or `portable`. |
| `shucked.environment.cwd` | empty | Explicit launch directory for relative checks. |
| `shucked.environment.targetInventory` | empty | Captured target inventory to analyze against. |
| `shucked.history.session` | `false` | Suggest commands from explicitly attached sessions. |
| `shucked.history.files` | `false` | Suggest commands from host history files. |
| `shucked.server.path` | empty | Use a custom `shucked` or `shucked-server` binary. |



## Learn more

- [README](https://github.com/fredrir/shucked)
- [Contributing](https://github.com/fredrir/shucked/blob/main/CONTRIBUTING.md)

## License

[MIT License](https://github.com/fredrir/shucked)