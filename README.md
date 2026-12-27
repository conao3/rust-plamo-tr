<p align="center"><img src="docs/assets/banner.png" alt="plamo-tr" width="880"></p>
<p align="center"><strong>Translate text from the command line with PLaMo Translate</strong></p>
<p align="center"><a href="https://github.com/conao3/rust-plamo-tr/actions/workflows/ci.yml"><img src="https://github.com/conao3/rust-plamo-tr/actions/workflows/ci.yml/badge.svg?branch=master" alt="CI"></a> <a href="LICENSE"><img src="https://img.shields.io/github/license/conao3/rust-plamo-tr" alt="License: Apache-2.0"></a> <a href="https://github.com/conao3/rust-plamo-tr/stargazers"><img src="https://img.shields.io/github/stars/conao3/rust-plamo-tr?style=flat" alt="GitHub stars"></a></p>
<p align="center"><a href="#quick-start">Quick start</a> | <a href="#usage">Usage</a> | <a href="#documentation">Documentation</a> | <a href="#license">License</a></p>
<h1>plamo-tr</h1>

Calling the PLaMo Translate API from scripts, editors, or Rust programs requires boilerplate HTTP requests, credential loading, and format flags. `plamo-tr` is an unofficial CLI and Rust library for the PLaMo Translate API with an AWS-CLI-style command grammar (`text translate-text`, `language list-languages`). It reads your PLaMo auth file and handles plain text, HTML, stdin pipelines, and writing style options from one binary.

## Quick start

```bash
# Run once with Nix
nix run github:conao3/rust-plamo-tr -- --help

# Install into your Nix profile
nix profile install github:conao3/rust-plamo-tr

# Or install from Git with Cargo
cargo install --git https://github.com/conao3/rust-plamo-tr
```

Configure your PLaMo auth file before running translation commands (see [docs/reference.md](docs/reference.md) for the file path and format).

## Usage

Translate text inline or from standard input with explicit language codes, input formats, and writing styles:

```bash
# Translate plain text
plamo-tr text translate-text \
  --source-language-code ja \
  --target-language-code en \
  --text "コマンドラインから翻訳できます。"
# => You can translate from the command line.

# Translate HTML from stdin with a writing style
echo "<p>Release notes for version 1.0.</p>" | plamo-tr text translate-text \
  --stdin \
  --input-format html \
  --source-language-code en \
  --target-language-code ja \
  --writing-style polite

# List supported language codes
plamo-tr language list-languages
```

### Key capabilities

- **AWS-CLI-style grammar**: Predictable resource and action subcommands (`text translate-text`, `language list-languages`).
- **Flexible input modes**: Supports `--text`, `--stdin`, and `--input-format plain|html`.
- **Language and tone control**: Configurable `--source-language-code`, `--target-language-code`, and `--writing-style`.
- **CLI and Rust library**: Reuse the same API client inside Rust binaries and automation scripts.

## Documentation

- [docs/reference.md](docs/reference.md): PLaMo auth file setup, full CLI option reference, writing style values, and Rust library examples.

## License

Licensed under the [Apache License, Version 2.0](LICENSE). Copyright `conao3`. `plamo-tr` is an unofficial client for the PLaMo Translate API.
