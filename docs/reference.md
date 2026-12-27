# plamo-tr Reference

CLI commands, authentication, and Rust library usage. See [README.md](../README.md).

## Commands

The command line follows the grammar of the AWS CLI: `plamo-tr [global options] <command> <subcommand> [--parameter value ...]`. You name each parameter; `plamo-tr` takes no positional arguments.

| Command | Subcommand | Output |
|---|---|---|
| `text` | `translate-text` | `TranslatedText`, `SourceLanguageCode` (`null` when PLaMo Translate detects it), `TargetLanguageCode` |
| `language` | `list-languages` | `Languages`, a list of `LanguageCode` and `LanguageName` |

### `text translate-text`

| Parameter | Meaning |
|---|---|
| `--text <TEXT>` | Text to translate, or `file://PATH` for a UTF-8 file. Use either this or `--stdin`. Write `--text=<TEXT>` when the text starts with a hyphen. |
| `--stdin` | Read UTF-8 text from standard input until EOF. |
| `--input-format <plain\|html>` | Source text format. Defaults to `plain`; use `html` to translate HTML while preserving tags. |
| `--source-language-code <LANG>` | Source language. When omitted, PLaMo Translate or `plamo-tr` detects it (see below). |
| `--target-language-code <LANG>` | Target language. When omitted, `plamo-tr` translates Japanese text into English and anything else into Japanese. |
| `--writing-style <plain\|polite>` | Writing style of the translation. |
| `--auth-file <PATH>` | Login file (see [Login](#login)). Defaults to `PLAMO_AUTH_FILE`, then the user config directory. |

PLaMo Translate translates between Japanese or English and the other supported languages, so either the source or the target must be `ja` or `en`. When you omit the source and the target is `ja` or `en`, PLaMo Translate detects the source language itself. For other targets, `plamo-tr` detects the source language locally with [whatlang](https://github.com/greyblake/whatlang-rs) and sends it with the request.

### Input from files or stdin

Use `--text file://article.txt` for a UTF-8 file, or pipe data into `--stdin`:

```console
$ plamo-tr text translate-text --stdin --input-format html < article.html
```

The older `--text file:///dev/stdin` syntax still works on systems with `/dev/stdin`. Empty and whitespace-only input is rejected. Other input is sent without trimming, including Unicode, indentation, and trailing line breaks.

### Global options

| Option | Meaning |
|---|---|
| `--output <json\|text\|table>` | Output format. Defaults to `json`. `text` separates fields with tabs and keeps embedded newlines and tabs. Use JSON for an unambiguous machine-readable result. `table` shows multiline cells and escapes tabs and other control characters. |
| `--debug` | Print non-sensitive request options and diagnostic context to stderr. Translation input, auth paths, credentials, URLs with query values, and raw server error bodies are omitted. |
| `--version` | Print the version. |

`help` prints the help of each level: `plamo-tr help`, `plamo-tr text help`, `plamo-tr text translate-text help`.

### Exit codes

| Exit code | Meaning |
|---|---|
| 0 | Success. |
| 252 | The command line or a parameter is invalid (unknown command or parameter, unsupported language code, missing, unreadable, or blank input). |
| 254 | PLaMo Translate cannot handle the request: it answered with an HTTP or protocol error (including a rejected login), the language pair is not supported, or the source language cannot be detected for a target other than `ja` or `en`. |
| 255 | Any other failure, such as an unreadable auth file, a connection failure, a timeout, an interrupted response, or an unwritable stdout. |

### Timeouts and retries

Each HTTP request has a 10-second connection timeout and a 5-minute total timeout that includes reading the whole response stream. Translation requests retry connection failures and HTTP 429, 500, 502, 503, and 504 up to four total attempts. When present, a numeric `Retry-After` is honored up to 30 seconds; a longer wait, an HTTP-date, or an unrecognized value is returned as an HTTP error instead of retrying too early. Otherwise, waits are 5, 10, and 15 seconds. Token refreshes, timeouts after connection, and interrupted response streams are not replayed.

## Login

`plamo-tr` uses the login of the PLaMo Translate web app. Sign in at <https://translate.preferredai.jp/>, open the developer tools console on that page, and run:

```js
await new Promise((resolve) => {
  indexedDB.open("firebaseLocalStorageDb").onsuccess = (event) => {
    const store = event.target.result
      .transaction("firebaseLocalStorage")
      .objectStore("firebaseLocalStorage");
    store.getAll().onsuccess = (rows) => {
      const user = rows.target.result.find((row) => row.value?.stsTokenManager)?.value;
      resolve(JSON.stringify({ apiKey: user.apiKey, refreshToken: user.stsTokenManager.refreshToken }));
    };
  };
});
```

Save the printed JSON as `plamo-tr/auth.json` in the user config directory (`~/.config/plamo-tr/auth.json` on Linux, `~/Library/Application Support/plamo-tr/auth.json` on macOS) and make it readable only by you:

```console
$ mkdir -p ~/.config/plamo-tr
$ install -m 600 /dev/stdin ~/.config/plamo-tr/auth.json <<'EOF'
{"apiKey":"...","refreshToken":"..."}
EOF
```

To keep the file elsewhere, point `PLAMO_AUTH_FILE` or `--auth-file` at it.

> [!WARNING]
> The refresh token is a long-lived credential for your PLaMo account. Do not share it.

Translations count toward the browser extension quota of your plan (unlimited on the Lite plan), not the text translation quota.

## Library

The crate also builds as a library (`plamo_tr`) for tools that translate many texts. `Translator::translate_batch` sends several texts in one request, in plain text or HTML (it keeps the tags), and renews the ID token while a long job runs.

```toml
[dependencies]
plamo-tr = { git = "https://github.com/conao3/rust-plamo-tr" }
```

```rust
use plamo_tr::api::{Auth, Format, Options, Translator};
use plamo_tr::lang::Direction;

let translator = Translator::sign_in(&Auth::load("auth.json".as_ref())?)?;
let direction = Direction { source: Some("en"), target: "ja" };
let options = Options { direction: &direction, format: Format::Html, writing_style: None };
let translations = translator.translate_batch(&["<code>C-x C-f</code> visits a file.", "Fonts"], &options)?;
```
