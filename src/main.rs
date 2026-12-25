mod output;

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, anyhow};
use clap::{ArgGroup, Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use serde::{Serialize, Serializer};
use serde_json::{Value, json};

use plamo_tr::api::{Auth, Format, Options, ServiceError, Translator};
use plamo_tr::lang::{LANGUAGES, parse_language, resolve};

use output::OutputFormat;

const GLOBAL_OPTIONS_WITH_VALUE: &[&str] = &["--output"];

/// Translate text with PLaMo Translate through the browser extension API.
#[derive(Parser)]
#[command(version, disable_help_subcommand = true, subcommand_required = true)]
struct Cli {
    /// Format of the output.
    #[arg(long, global = true, help_heading = "Global Options", value_enum, default_value_t = OutputFormat::Json)]
    output: OutputFormat,

    /// Print non-sensitive request options and diagnostic context to stderr.
    #[arg(long, global = true, help_heading = "Global Options")]
    debug: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Translate text.
    #[command(subcommand_required = true)]
    Text {
        #[command(subcommand)]
        command: TextCommand,
    },
    /// Languages supported by PLaMo Translate.
    #[command(subcommand_required = true)]
    Language {
        #[command(subcommand)]
        command: LanguageCommand,
    },
}

#[derive(Subcommand)]
enum TextCommand {
    /// Translate a text.
    ///
    /// Without --source-language-code the source language is detected
    /// automatically. Without --target-language-code, Japanese text is
    /// translated into English and anything else into Japanese. Either the
    /// source or the target must be ja or en.
    TranslateText(TranslateTextArgs),
}

#[derive(Subcommand)]
enum LanguageCommand {
    /// List the supported language codes.
    ListLanguages,
}

#[derive(Args)]
#[command(group(ArgGroup::new("input").required(true)))]
struct TranslateTextArgs {
    /// Text to translate, or file://PATH to read a UTF-8 file.
    #[arg(long, group = "input")]
    text: Option<String>,

    /// Read UTF-8 text from standard input.
    #[arg(long, group = "input")]
    stdin: bool,

    /// Format of the source text (HTML keeps tags).
    #[arg(long, value_enum, default_value = "plain")]
    input_format: InputFormat,

    /// Source language code (detected when omitted).
    #[arg(long, value_parser = parse_language_code)]
    source_language_code: Option<LanguageCode>,

    /// Target language code (en for Japanese text, ja otherwise).
    #[arg(long, value_parser = parse_language_code)]
    target_language_code: Option<LanguageCode>,

    /// Writing style of the translation.
    #[arg(long, value_enum)]
    writing_style: Option<WritingStyle>,

    /// JSON file with the apiKey and refreshToken of a PLaMo Translate login.
    /// Defaults to $PLAMO_AUTH_FILE, then plamo-tr/auth.json in the user
    /// config directory.
    #[arg(long)]
    auth_file: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
enum InputFormat {
    Plain,
    Html,
}

impl From<InputFormat> for Format {
    fn from(format: InputFormat) -> Self {
        match format {
            InputFormat::Plain => Self::Plain,
            InputFormat::Html => Self::Html,
        }
    }
}

#[derive(Clone, Copy, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
enum WritingStyle {
    Plain,
    Polite,
}

impl WritingStyle {
    fn as_str(self) -> &'static str {
        match self {
            WritingStyle::Plain => "plain",
            WritingStyle::Polite => "polite",
        }
    }
}

#[derive(Clone, Copy)]
struct LanguageCode(&'static str);

impl Serialize for LanguageCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

fn parse_language_code(value: &str) -> Result<LanguageCode, String> {
    parse_language(value).map(LanguageCode)
}

fn read_input(args: &TranslateTextArgs, mut stdin: impl Read) -> Result<String, Failure> {
    let text = if args.stdin {
        let mut text = String::new();
        stdin.read_to_string(&mut text).map_err(|error| {
            usage(format!(
                "failed to read UTF-8 text from stdin ({})",
                error.kind()
            ))
        })?;
        text
    } else {
        let value = args
            .text
            .as_deref()
            .ok_or_else(|| usage("provide --text or --stdin"))?;
        match value.strip_prefix("file://") {
            Some(path) => std::fs::read_to_string(path).map_err(|error| {
                usage(format!(
                    "failed to read the UTF-8 text file ({})",
                    error.kind()
                ))
            })?,
            None => value.to_owned(),
        }
    };
    if text.trim().is_empty() {
        return Err(usage("input text is empty"));
    }
    Ok(text)
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct TranslateTextOutput {
    translated_text: String,
    source_language_code: Option<&'static str>,
    target_language_code: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ListLanguagesOutput {
    languages: Vec<LanguageOutput>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct LanguageOutput {
    language_code: &'static str,
    language_name: &'static str,
}

enum Failure {
    Usage(anyhow::Error),
    Target(anyhow::Error),
    Other(anyhow::Error),
}

impl Failure {
    fn exit_code(&self) -> u8 {
        match self {
            Failure::Usage(_) => 252,
            Failure::Target(_) => 254,
            Failure::Other(_) => 255,
        }
    }

    fn error(&self) -> &anyhow::Error {
        match self {
            Failure::Usage(error) | Failure::Target(error) | Failure::Other(error) => error,
        }
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        if error.downcast_ref::<ServiceError>().is_some() {
            Failure::Target(error)
        } else {
            Failure::Other(error)
        }
    }
}

fn usage(message: impl std::fmt::Display) -> Failure {
    Failure::Usage(anyhow!("{message}"))
}

/// Write a line to stderr. An unwritable stderr must not change the exit code,
/// and `eprintln!` panics on one.
fn print_diagnostic(message: std::fmt::Arguments) {
    let _ = writeln!(io::stderr(), "{message}");
}

/// Print the help, the version, or a command line error reported by clap.
fn print_clap(error: &clap::Error) -> ExitCode {
    let printed = error.print();
    if error.use_stderr() {
        return ExitCode::from(252);
    }
    match printed.and_then(|()| io::stdout().flush()) {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => {
            print_diagnostic(format_args!(
                "error: failed to write stdout ({})",
                error.kind()
            ));
            ExitCode::from(255)
        }
        _ => ExitCode::SUCCESS,
    }
}

/// Turn a trailing `help` word into `--help`, so that `help` works at every
/// level of the command tree.
fn rewrite_help(mut args: Vec<OsString>) -> Vec<OsString> {
    let mut index = 1;
    while index < args.len() {
        let arg = args[index].to_string_lossy();
        if GLOBAL_OPTIONS_WITH_VALUE.contains(&arg.as_ref()) {
            index += 2;
            continue;
        }
        if arg == "help" && index == args.len() - 1 {
            args[index] = "--help".into();
            break;
        }
        let is_global = arg == "--debug"
            || GLOBAL_OPTIONS_WITH_VALUE
                .iter()
                .any(|option| arg.starts_with(&format!("{option}=")));
        if arg.starts_with('-') && !is_global {
            break;
        }
        index += 1;
    }
    args
}

fn default_auth_file() -> anyhow::Result<PathBuf> {
    if let Some(path) = std::env::var_os("PLAMO_AUTH_FILE") {
        return Ok(path.into());
    }
    let dir = dirs::config_dir().context("could not determine the user config directory")?;
    Ok(dir.join("plamo-tr").join("auth.json"))
}

fn translate_text(args: TranslateTextArgs, debug: bool) -> Result<Value, Failure> {
    if debug {
        print_diagnostic(format_args!(
            "parameters: {}",
            serde_json::to_string(&json!({
                "SourceLanguageCode": args.source_language_code,
                "TargetLanguageCode": args.target_language_code,
                "WritingStyle": args.writing_style,
                "InputFormat": args.input_format,
            }))
            .unwrap_or_default()
        ));
    }
    let text = read_input(&args, io::stdin().lock())?;
    let direction = resolve(
        args.source_language_code.map(|code| code.0),
        args.target_language_code.map(|code| code.0),
        &text,
    )
    .map_err(Failure::Target)?;
    let auth_file = match args.auth_file {
        Some(path) => path,
        None => default_auth_file()?,
    };
    let translator = Translator::sign_in(&Auth::load(&auth_file)?)?;
    let options = Options {
        direction: &direction,
        format: args.input_format.into(),
        writing_style: args.writing_style.map(WritingStyle::as_str),
    };
    let translated_text = translator.translate_batch(&[&text], &options)?.remove(0);
    to_value(TranslateTextOutput {
        translated_text,
        source_language_code: direction.source,
        target_language_code: direction.target,
    })
}

fn list_languages() -> ListLanguagesOutput {
    ListLanguagesOutput {
        languages: LANGUAGES
            .iter()
            .map(|language| LanguageOutput {
                language_code: language.code,
                language_name: language.name,
            })
            .collect(),
    }
}

fn to_value(output: impl Serialize) -> Result<Value, Failure> {
    serde_json::to_value(output).map_err(|error| Failure::Other(error.into()))
}

fn run(cli: Cli) -> Result<Value, Failure> {
    match cli.command {
        Command::Text {
            command: TextCommand::TranslateText(args),
        } => translate_text(args, cli.debug),
        Command::Language {
            command: LanguageCommand::ListLanguages,
        } => to_value(list_languages()),
    }
}

fn write_output(
    value: &Value,
    format: OutputFormat,
    mut stdout: impl Write,
) -> Result<(), Failure> {
    match writeln!(stdout, "{}", output::render(value, format)).and_then(|()| stdout.flush()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(Failure::Other(anyhow!(
            "failed to write stdout ({})",
            error.kind()
        ))),
    }
}

fn main() -> ExitCode {
    let args = rewrite_help(std::env::args_os().collect());
    let matches = match Cli::command().try_get_matches_from(args) {
        Ok(matches) => matches,
        Err(error) => return print_clap(&error),
    };
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(error) => return print_clap(&error),
    };
    let format = cli.output;
    let debug = cli.debug;
    let result = run(cli).and_then(|value| write_output(&value, format, io::stdout().lock()));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            if debug {
                print_diagnostic(format_args!("error: {:?}", failure.error()));
            } else {
                print_diagnostic(format_args!("error: {:#}", failure.error()));
            }
            ExitCode::from(failure.exit_code())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    fn parse(words: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(rewrite_help(args(words)))
    }

    #[test]
    fn help_works_at_every_level() {
        for words in [
            &["plamo-tr", "help"][..],
            &["plamo-tr", "text", "help"],
            &[
                "plamo-tr",
                "--output",
                "text",
                "text",
                "translate-text",
                "help",
            ],
        ] {
            let error = parse(words).err().expect("help is not a command");
            assert_eq!(error.kind(), clap::error::ErrorKind::DisplayHelp);
        }
    }

    #[test]
    fn help_as_a_parameter_value_is_kept() {
        let cli = parse(&["plamo-tr", "text", "translate-text", "--text", "help"]).unwrap();
        let Command::Text {
            command: TextCommand::TranslateText(args),
        } = cli.command
        else {
            panic!("parsed another command");
        };
        assert_eq!(args.text.as_deref(), Some("help"));
    }

    #[test]
    fn rejects_positional_arguments() {
        assert!(parse(&["plamo-tr", "text", "translate-text", "こんにちは"]).is_err());
    }

    fn translation_args(words: &[&str]) -> TranslateTextArgs {
        let command = parse(words).unwrap().command;
        match command {
            Command::Text {
                command: TextCommand::TranslateText(args),
            } => args,
            _ => panic!("parsed another command"),
        }
    }

    #[test]
    fn stdin_preserves_unicode_and_surrounding_whitespace() {
        let args = translation_args(&["plamo-tr", "text", "translate-text", "--stdin"]);
        let sample = "  first line\n続き\r\n";
        assert_eq!(
            read_input(&args, sample.as_bytes()).ok().as_deref(),
            Some(sample)
        );
        assert_eq!(
            read_input(&args, "\t\r\n".as_bytes())
                .err()
                .unwrap()
                .exit_code(),
            252
        );
        assert_eq!(
            read_input(&args, [0xff].as_slice())
                .err()
                .unwrap()
                .exit_code(),
            252
        );
    }

    #[test]
    fn literal_preserves_surrounding_whitespace_and_accepts_html() {
        let sample = "  <p>こんにちは</p>\n";
        let args = translation_args(&[
            "plamo-tr",
            "text",
            "translate-text",
            "--text",
            sample,
            "--input-format",
            "html",
        ]);
        assert_eq!(Format::from(args.input_format), Format::Html);
        assert_eq!(read_input(&args, io::empty()).ok().as_deref(), Some(sample));
    }

    #[test]
    fn broken_stdout_pipe_is_not_a_panic() {
        struct BrokenPipe;
        impl Write for BrokenPipe {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert!(write_output(&json!("output"), OutputFormat::Json, BrokenPipe).is_ok());
    }

    #[test]
    fn service_errors_exit_with_254() {
        let failure = Failure::from(anyhow::Error::new(ServiceError("quota".into())));
        assert_eq!(failure.exit_code(), 254);
        assert_eq!(Failure::from(anyhow!("network")).exit_code(), 255);
    }

    #[test]
    fn languages_are_listed_with_pascal_case_keys() {
        let value = to_value(list_languages()).ok().unwrap();
        assert_eq!(
            value["Languages"][0],
            json!({"LanguageCode": "ja", "LanguageName": "Japanese"})
        );
    }
}
