mod browser;
mod cache;
mod config;
mod engines;
mod http;
mod read;

use std::env;
use std::io::{self, IsTerminal, Read, Write};
use std::process;
use std::time::{Duration, Instant};

use engines::{Backend, Engine, Hit, Locale, Options};
use serde_json::json;
use theme::{Role, Theme};
use unicode_width::UnicodeWidthStr;

const DEFAULT_LIMIT: usize = 5;
const MAX_LIMIT: usize = 50;
const DEFAULT_TIMEOUT_SECS: u64 = 15;
const DEFAULT_WIDTH: usize = 80;
const MAX_QUERY_BYTES: u64 = 64 * 1024;

struct Args {
    query: Option<String>,
    limit: usize,
    engine: Engine,
    json: bool,
    urls: bool,
    read: Option<String>,
    reader_fallback: bool,
    no_pager: bool,
    slow: bool,
    speak: bool,
    mode: output::Mode,
    timeout: Duration,
    searx_url: Option<String>,
    backend: Backend,
    obscura: Option<String>,
    stealth: bool,
    verbose: bool,
    locale: Locale,
    no_wrap: bool,
}

fn usage(code: i32) -> ! {
    let text = format!(
        "A Rust CLI to search the web

Usage: web-search [OPTIONS] <QUERY>...
       web-search -r <N|URL> [QUERY]...

Engines:
  auto    Try ddg, then brave (with a key), then searx when configured, then bing
  ddg     DuckDuckGo HTML results, no key needed
  bing    Bing web results, no key needed
  searx   SearXNG instance from --searx-url or SEARX_URL
  brave   Brave Search API, needs BRAVE_API_KEY

Backends:
  http      Plain HTTP requests with the engines above (default)
  obscura   Render pages with the Obscura CLI; auto means ddg, then bing

Options:
  -n, --limit <N>       Number of results (default: {DEFAULT_LIMIT}, max: {MAX_LIMIT})
  -e, --engine <NAME>   Search engine: {names}
  -r, --read <N|URL>    Print result n, or the URL, as plain text
      --no-reader       Do not retry client-side pages through r.jina.ai
      --no-pager        Print to stdout instead of the pager
      --slow            Print output at 1200 characters per minute
      --no-wrap         Do not wrap prose to the terminal width
      --speak           Read the --read page aloud with Piper
      --searx-url <URL> SearXNG base URL (no default)
      --backend <NAME>  Fetch backend: http or obscura (default: http)
      --obscura <PATH>  Obscura binary (default: obscura in PATH)
      --stealth         Pass --stealth to Obscura
      --locale <TAG>    Search language and region: tr, tr-TR (default: en-US)
      --json            Print results as JSON
      --urls            Print only the result URLs
  -t, --timeout <SECS>  Timeout in seconds (default: {DEFAULT_TIMEOUT_SECS})
  -v, --verbose         Print engine and timing to stderr
  -h, --help            Print help
  -V, --version         Print version
",
        names = Engine::NAMES
    );

    if code == 0 {
        let mut out = io::stdout().lock();
        match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
            Err(error) => {
                eprintln!("error: could not write output: {error}");
                process::exit(1);
            }
        }
    } else {
        let _ = io::stderr().lock().write_all(text.as_bytes());
    }
    process::exit(code);
}

fn fatal(message: &str) -> ! {
    eprintln!("error: {message}");
    process::exit(1);
}

fn parse_args() -> Args {
    let mut arguments = Vec::new();
    for argument in env::args_os().skip(1) {
        match argument.into_string() {
            Ok(text) => arguments.push(text),
            Err(_) => {
                eprintln!("error: arguments must be valid UTF-8");
                process::exit(2);
            }
        }
    }
    if arguments.is_empty() && io::stdin().is_terminal() {
        usage(0);
    }
    parse_args_from(arguments)
}

fn parse_args_from(arguments: Vec<String>) -> Args {
    let no_arguments = arguments.is_empty();
    let asks_for_help = arguments
        .iter()
        .take_while(|argument| argument.as_str() != "--")
        .any(|argument| matches!(argument.as_str(), "-h" | "--help" | "-V" | "--version"));
    let config = if asks_for_help {
        config::Config::default()
    } else {
        config::load().unwrap_or_else(|error| fatal(&error))
    };
    let engine = config
        .engine()
        .unwrap_or_else(|error| fatal(&error))
        .unwrap_or(Engine::Auto);
    let backend = config
        .backend()
        .unwrap_or_else(|error| fatal(&error))
        .unwrap_or(Backend::Http);
    let locale = config
        .locale()
        .unwrap_or_else(|error| fatal(&error))
        .unwrap_or_else(|| Locale::parse(Locale::DEFAULT).expect("the default locale is valid"));
    let mut args = Args {
        query: None,
        limit: config.limit.unwrap_or(DEFAULT_LIMIT),
        engine,
        json: false,
        urls: false,
        read: None,
        reader_fallback: true,
        no_pager: false,
        slow: false,
        speak: false,
        mode: output::Mode::Stdout,
        timeout: Duration::from_secs(config.timeout.unwrap_or(DEFAULT_TIMEOUT_SECS)),
        searx_url: config.searx_url,
        backend,
        obscura: None,
        stealth: false,
        verbose: false,
        locale,
        no_wrap: config.wrap == Some(false),
    };
    let mut words = Vec::new();
    let mut searx_url_set = false;
    let mut argv = arguments.into_iter();
    let mut end_of_options = false;

    while let Some(arg) = argv.next() {
        if end_of_options {
            words.push(arg);
            continue;
        }
        if arg == "--" {
            end_of_options = true;
            continue;
        }
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with('-') => {
                (flag.to_string(), Some(value.to_string()))
            }
            _ => (arg.clone(), None),
        };

        let mut take_value = |name: &str| -> String {
            inline.clone().unwrap_or_else(|| {
                argv.next().unwrap_or_else(|| {
                    eprintln!("error: {name} needs a value");
                    usage(2);
                })
            })
        };

        match flag.as_str() {
            "-h" | "--help" => usage(0),
            "-V" | "--version" => {
                let text = format!("web-search {}\n", env!("CARGO_PKG_VERSION"));
                let mut out = io::stdout().lock();
                match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
                    Err(error) => {
                        eprintln!("error: could not write output: {error}");
                        process::exit(1);
                    }
                }
                process::exit(0);
            }
            "-n" | "--limit" => {
                let value = take_value("--limit");
                args.limit = value.parse().unwrap_or_else(|_| {
                    eprintln!("error: --limit must be a number");
                    usage(2);
                });
                if !(1..=MAX_LIMIT).contains(&args.limit) {
                    eprintln!("error: --limit must be between 1 and {MAX_LIMIT}");
                    usage(2);
                }
            }
            "-e" | "--engine" => {
                let value = take_value("--engine");
                args.engine = Engine::parse(&value).unwrap_or_else(|| {
                    eprintln!("error: unknown engine: {value}");
                    eprintln!("available engines: {}", Engine::NAMES);
                    usage(2);
                });
            }
            "-r" | "--read" => {
                let value = take_value("--read");
                if value.trim().is_empty() {
                    eprintln!("error: --read needs a result number or a URL");
                    usage(2);
                }
                args.read = Some(value);
            }
            "--no-reader" => args.reader_fallback = false,
            "--no-pager" => args.no_pager = true,
            "--slow" => args.slow = true,
            "--no-wrap" => args.no_wrap = true,
            "--speak" => args.speak = true,
            "--searx-url" => {
                let value = take_value("--searx-url");
                if value.trim().is_empty() {
                    eprintln!("error: --searx-url must not be empty");
                    usage(2);
                }
                args.searx_url = Some(value);
                searx_url_set = true;
            }
            "--backend" => {
                let value = take_value("--backend");
                args.backend = Backend::parse(&value).unwrap_or_else(|| {
                    eprintln!("error: unknown backend: {value}");
                    eprintln!("available backends: {}", Backend::NAMES);
                    usage(2);
                });
            }
            "--obscura" => {
                let value = take_value("--obscura");
                if value.trim().is_empty() {
                    eprintln!("error: --obscura must not be empty");
                    usage(2);
                }
                args.obscura = Some(value);
            }
            "--stealth" => args.stealth = true,
            "--locale" => {
                let value = take_value("--locale");
                args.locale = Locale::parse(&value).unwrap_or_else(|error| {
                    eprintln!("error: {error}");
                    usage(2);
                });
            }
            "-t" | "--timeout" => {
                let value = take_value("--timeout");
                let seconds: u64 = value.parse().unwrap_or_else(|_| {
                    eprintln!("error: --timeout must be a number of seconds");
                    usage(2);
                });
                if seconds == 0 {
                    eprintln!("error: --timeout must be at least 1 second");
                    usage(2);
                }
                args.timeout = Duration::from_secs(seconds);
            }
            "--json" => args.json = true,
            "--urls" => args.urls = true,
            "-v" | "--verbose" => args.verbose = true,
            _ if arg.starts_with('-') && arg != "-" => {
                eprintln!("error: unknown option: {arg}");
                usage(2);
            }
            _ => words.push(arg),
        }
    }

    if args.json && args.urls {
        eprintln!("error: --json and --urls cannot be combined");
        usage(2);
    }
    if args.read.is_some() && (args.json || args.urls) {
        eprintln!("error: --read cannot be combined with --json or --urls");
        usage(2);
    }
    // Speaking a page that a pager holds hostage helps nobody.
    args.mode = output::Mode::resolve(args.no_pager || args.speak, args.slow);
    if args.slow && (args.json || args.urls) {
        eprintln!("error: output modes cannot be combined with --json or --urls");
        usage(2);
    }
    if args.speak {
        if args.read.is_none() {
            eprintln!("error: --speak only works with --read");
            usage(2);
        }
        if args.slow {
            eprintln!("error: --speak cannot be combined with --slow");
            usage(2);
        }
        if args.locale.language() != "en" {
            eprintln!("error: --speak only speaks English; use --locale en-US");
            usage(2);
        }
    }
    if args.backend == Backend::Obscura {
        if matches!(args.engine, Engine::Searx | Engine::Brave) {
            eprintln!("error: the obscura backend supports only auto, ddg, and bing");
            usage(2);
        }
        if searx_url_set {
            eprintln!("error: --searx-url does not apply to the obscura backend");
            usage(2);
        }
        if !args.reader_fallback {
            eprintln!("error: --no-reader does not apply to the obscura backend");
            usage(2);
        }
    } else {
        if args.stealth {
            eprintln!("error: --stealth requires --backend obscura");
            usage(2);
        }
        if args.obscura.is_some() {
            eprintln!("error: --obscura requires --backend obscura");
            usage(2);
        }
    }

    args.query = read_query(words);

    if let Some(target) = &args.read
        && !is_url(target)
        && target
            .parse::<usize>()
            .ok()
            .filter(|number| *number > 0)
            .is_none()
    {
        eprintln!("error: --read needs a result number or an http(s) URL");
        usage(2);
    }

    if args.query.is_none() && args.read.is_none() {
        usage(if no_arguments { 0 } else { 2 });
    }

    args
}

impl Args {
    fn width(&self) -> usize {
        if self.no_wrap { 0 } else { terminal_width() }
    }

    fn obscura_binary(&self) -> String {
        self.obscura
            .clone()
            .or_else(|| {
                env::var("WEB_SEARCH_OBSCURA")
                    .ok()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
            })
            .unwrap_or_else(|| "obscura".to_string())
    }
}

/// A query comes from the arguments, or from stdin when it is piped in. There is
/// never a prompt: reading a cached result needs no query at all.
fn read_query(words: Vec<String>) -> Option<String> {
    let query = words.join(" ");
    if !query.trim().is_empty() {
        return Some(query);
    }

    let mut input = String::new();
    let mut stdin = io::stdin();
    if !stdin.is_terminal()
        && stdin
            .by_ref()
            .take(MAX_QUERY_BYTES)
            .read_to_string(&mut input)
            .is_ok()
    {
        let piped = input.trim();
        if !piped.is_empty() {
            return Some(piped.to_string());
        }
    }

    None
}

fn terminal_width() -> usize {
    terminal_size::terminal_size()
        .map(|(width, _)| width.0 as usize)
        .or_else(|| {
            env::var("COLUMNS")
                .ok()
                .and_then(|value| value.parse::<usize>().ok())
        })
        .filter(|width| *width > 0)
        .unwrap_or(DEFAULT_WIDTH)
        .clamp(40, 100)
}

pub(crate) fn wrap(text: &str, width: usize) -> Vec<String> {
    if width == 0 {
        return if text.is_empty() {
            Vec::new()
        } else {
            vec![text.to_string()]
        };
    }
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut line_width = 0;

    for word in text.split_whitespace() {
        let word_width = word.width();
        if line.is_empty() {
            line.push_str(word);
            line_width = word_width;
        } else if line_width + 1 + word_width <= width {
            line.push(' ');
            line.push_str(word);
            line_width += 1 + word_width;
        } else {
            lines.push(std::mem::take(&mut line));
            line.push_str(word);
            line_width = word_width;
        }
    }

    if !line.is_empty() {
        lines.push(line);
    }

    lines
}

/// The number is printed as `1.` followed by a space, so the title starts
/// `number_width + 2` columns in. With wrapping disabled (width 0), the title
/// must stay on one line instead of falling back to the one-column minimum.
fn title_width(width: usize, number_width: usize) -> usize {
    if width == 0 {
        0
    } else {
        width.saturating_sub(number_width + 2).max(1)
    }
}

fn print_results(hits: &[Hit], args: &Args) -> io::Result<()> {
    if args.json {
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let results: Vec<_> = hits
            .iter()
            .map(|hit| {
                json!({
                    "title": hit.title,
                    "url": hit.url,
                    "snippet": hit.snippet,
                    "engine": hit.engine,
                })
            })
            .collect();
        writeln!(out, "{}", serde_json::to_string_pretty(&results)?)?;
        return Ok(());
    }

    if args.urls {
        let stdout = io::stdout();
        let mut out = stdout.lock();
        for hit in hits {
            writeln!(out, "{}", sanitize(&hit.url))?;
        }
        return Ok(());
    }

    let mut out = Vec::new();
    let width = args.width();
    let number_width = hits.len().max(1).to_string().len();
    let theme = if args.mode.decorated() {
        Theme::auto()
    } else {
        Theme::plain()
    };

    for (index, hit) in hits.iter().enumerate() {
        if index > 0 {
            writeln!(out)?;
        }

        let number = format!("{:>number_width$}.", index + 1);
        let indent = " ".repeat(number_width + 2);
        let title_width = title_width(width, number_width);
        for (line_index, line) in wrap(&sanitize(&hit.title), title_width).iter().enumerate() {
            if line_index == 0 {
                writeln!(
                    out,
                    "{} {}",
                    theme.paint(Role::Accent, &number),
                    theme.paint(Role::Heading, line)
                )?;
            } else {
                writeln!(out, "{indent}{}", theme.paint(Role::Heading, line))?;
            }
        }
        writeln!(
            out,
            "{indent}{}",
            theme.paint(Role::Muted, &sanitize(&hit.url))
        )?;

        for line in wrap(
            &sanitize(&hit.snippet),
            width.saturating_sub(number_width + 2),
        ) {
            writeln!(out, "{indent}{line}")?;
        }
    }

    let text = String::from_utf8_lossy(&out);
    output::write(&text, args.mode)
}

fn print_page(title: &str, text: &str, theme: Theme, mode: output::Mode) -> io::Result<()> {
    let mut rendered = String::new();

    if !title.is_empty() {
        rendered.push_str(&theme.paint(Role::Heading, &sanitize(title)));
        rendered.push_str("\n\n");
    }

    rendered.push_str(sanitize(text).trim_end());
    rendered.push('\n');

    output::write(&rendered, mode)
}

/// Page and result text comes from the web and must not be able to send
/// escape sequences to the terminal.
fn sanitize(text: &str) -> String {
    text.chars()
        .filter(|character| *character == '\n' || *character == '\t' || !character.is_control())
        .collect()
}

fn main() {
    let args = parse_args();
    let options = Options {
        limit: args.limit,
        timeout: args.timeout,
        searx_url: args.searx_url.clone(),
        verbose: args.verbose,
        backend: args.backend,
        obscura: args.obscura_binary(),
        stealth: args.stealth,
        locale: args.locale.clone(),
    };

    let result = match args.read.as_deref() {
        Some(target) => read_result(&args, &options, target),
        None => search_result(&args, &options),
    };

    if let Err(message) = result {
        eprintln!("error: {}", sanitize(&message));
        process::exit(1);
    }
}

fn search_result(args: &Args, options: &Options) -> Result<(), String> {
    let hits = search(args, options)?;

    if hits.is_empty() && !args.json && !args.urls {
        eprintln!("no results");
        return Ok(());
    }

    ignore_broken_pipe(print_results(&hits, args))
}

fn search(args: &Args, options: &Options) -> Result<Vec<Hit>, String> {
    let Some(query) = args.query.as_deref() else {
        return Err("no query given".to_string());
    };

    let started = Instant::now();
    let hits = engines::search(args.engine, query, options)?;

    if args.verbose {
        let engine = hits.first().map_or(args.engine.name(), |hit| hit.engine);
        eprintln!(
            "web-search: {engine}: {} results in {} ms",
            hits.len(),
            started.elapsed().as_millis()
        );
        if hits.len() < args.limit {
            eprintln!(
                "web-search: {} of {} requested results available",
                hits.len(),
                args.limit
            );
        }
    }

    cache::save(query, &hits);
    Ok(hits)
}

fn read_result(args: &Args, options: &Options, target: &str) -> Result<(), String> {
    let (url, known_title) = if is_url(target) {
        (target.to_string(), None)
    } else {
        let index: usize = target
            .parse()
            .map_err(|_| format!("{target:?} is neither a result number nor an http(s) URL"))?;
        if index == 0 {
            return Err("result numbers start at 1".to_string());
        }

        let entries: Vec<cache::Entry> = if args.query.is_some() {
            search(args, options)?
                .into_iter()
                .map(|hit| cache::Entry {
                    title: hit.title,
                    url: hit.url,
                })
                .collect()
        } else {
            cache::load()
                .ok_or_else(|| {
                    "there is no previous search to pick from; pass a query or a URL".to_string()
                })?
                .results
        };

        let entry = entries.get(index - 1).ok_or_else(|| {
            format!(
                "there is no result {index}; the last search had {}",
                entries.len()
            )
        })?;
        if !is_url(&entry.url) {
            return Err("the cached result has an invalid URL; run the search again".to_string());
        }
        (entry.url.clone(), Some(entry.title.clone()))
    };

    let started = Instant::now();
    let width = args.width();
    let page = if options.backend == Backend::Obscura {
        browser::read_page(options, &url, width)
    } else {
        let read_options = read::ReadOptions {
            timeout: args.timeout,
            width,
            reader_fallback: args.reader_fallback,
        };
        read::read(&url, &read_options)
    }
    .map_err(|message| format!("{url}: {message}"))?;

    if args.verbose {
        eprintln!(
            "web-search: {}: {} chars in {} ms",
            page.via,
            page.text.chars().count(),
            started.elapsed().as_millis()
        );
    }

    let title = if page.title.is_empty() {
        known_title.unwrap_or_default()
    } else {
        page.title
    };

    let theme = if args.mode.decorated() {
        Theme::auto()
    } else {
        Theme::plain()
    };
    ignore_broken_pipe(print_page(&title, &page.text, theme, args.mode))?;
    if args.speak {
        let mut speech = String::new();
        if !title.is_empty() {
            speech.push_str(&title);
            speech.push_str("\n\n");
        }
        speech.push_str(&joined_text(&page.text));
        speak::say(&speech).map_err(|message| format!("{url}: {message}"))?;
    }
    Ok(())
}

fn is_url(value: &str) -> bool {
    url::Url::parse(value)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
}

fn ignore_broken_pipe(result: io::Result<()>) -> Result<(), String> {
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(format!("could not write output: {error}")),
    }
}

/// Pages are reflowed to the terminal width before printing. Joining the lines
/// inside a paragraph keeps Piper from pausing at every visual break.
fn joined_text(text: &str) -> String {
    let mut out = String::new();
    let mut current = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !current.is_empty() {
                out.push_str(&current);
                out.push('\n');
                current.clear();
            }
            out.push('\n');
        } else if line.starts_with('\t') || line.starts_with("    ") {
            if !current.is_empty() {
                out.push_str(&current);
                out.push('\n');
                current.clear();
            }
            out.push_str(line);
            out.push('\n');
        } else {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(trimmed);
        }
    }
    if !current.is_empty() {
        out.push_str(&current);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_query_words() {
        let args = parse_args_from(vec!["rust".into(), "async".into(), "book".into()]);
        assert_eq!(args.query.as_deref(), Some("rust async book"));
        assert_eq!(args.limit, DEFAULT_LIMIT);
        assert_eq!(args.engine, Engine::Auto);
        assert_eq!(args.backend, Backend::Http);
    }

    #[test]
    fn accepts_the_obscura_backend() {
        let args = parse_args_from(vec![
            "--backend=obscura".into(),
            "--stealth".into(),
            "--obscura".into(),
            "/opt/obscura".into(),
            "query".into(),
        ]);
        assert_eq!(args.backend, Backend::Obscura);
        assert!(args.stealth);
        assert_eq!(args.obscura.as_deref(), Some("/opt/obscura"));
        assert_eq!(args.query.as_deref(), Some("query"));
    }

    #[test]
    fn accepts_inline_and_separate_option_values() {
        let args = parse_args_from(vec![
            "--limit=3".into(),
            "-e".into(),
            "ddg".into(),
            "--timeout=5".into(),
            "query".into(),
        ]);
        assert_eq!(args.limit, 3);
        assert_eq!(args.engine, Engine::DuckDuckGo);
        assert_eq!(args.timeout, Duration::from_secs(5));
        assert_eq!(args.query.as_deref(), Some("query"));
    }

    #[test]
    fn a_lone_dash_is_part_of_the_query() {
        let args = parse_args_from(vec!["--json".into(), "-".into(), "x".into()]);
        assert!(args.json);
        assert_eq!(args.query.as_deref(), Some("- x"));
    }

    #[test]
    fn double_dash_ends_option_parsing() {
        let args = parse_args_from(vec!["-n".into(), "2".into(), "--".into(), "-n".into()]);
        assert_eq!(args.limit, 2);
        assert_eq!(args.query.as_deref(), Some("-n"));
    }

    #[test]
    fn a_result_can_be_read_without_a_query() {
        let args = parse_args_from(vec!["-r".into(), "2".into()]);
        assert_eq!(args.read.as_deref(), Some("2"));
        assert_eq!(args.query, None);
    }

    #[test]
    fn a_read_target_can_be_a_url() {
        let args = parse_args_from(vec!["--read=https://example.com/".into()]);
        assert!(is_url(args.read.as_deref().unwrap()));
        assert!(args.reader_fallback);
    }

    #[test]
    fn only_absolute_web_urls_are_read_targets() {
        assert!(is_url("HTTPS://example.com/"));
        assert!(!is_url("https://"));
        assert!(!is_url("file:///etc/passwd"));
        assert!(!is_url("javascript:alert(1)"));
    }

    #[test]
    fn the_reader_fallback_can_be_disabled() {
        let args = parse_args_from(vec!["--no-reader".into(), "-r".into(), "1".into()]);
        assert!(!args.reader_fallback);
    }

    #[test]
    fn wrapping_can_be_disabled() {
        let args = parse_args_from(vec!["--no-wrap".into(), "-r".into(), "1".into()]);
        assert!(args.no_wrap);
        assert_eq!(args.width(), 0);
        assert_eq!(wrap("one two three", 0), vec!["one two three".to_string()]);
    }

    #[test]
    fn output_modes_resolve() {
        let args = parse_args_from(vec!["-r".into(), "1".into()]);
        assert_eq!(args.mode, output::Mode::Stdout);

        let args = parse_args_from(vec!["--slow".into(), "-r".into(), "1".into()]);
        assert_eq!(args.mode, output::Mode::Slow);
    }

    #[test]
    fn strips_terminal_controls_from_output() {
        assert_eq!(sanitize("safe \x1b[31mred\x07\nnext"), "safe [31mred\nnext");
    }

    #[test]
    fn wraps_to_the_requested_width() {
        assert_eq!(
            wrap("one two three four", 9),
            vec!["one two", "three", "four"]
        );
        assert_eq!(wrap("", 80), Vec::<String>::new());
        assert_eq!(wrap("", 0), Vec::<String>::new());
        assert_eq!(wrap("one two", 0), vec!["one two"]);
    }

    #[test]
    fn wrapping_counts_display_columns_not_characters() {
        // Seven characters, but 13 terminal columns.
        assert_eq!(wrap("日本語 テスト", 7), vec!["日本語", "テスト"]);
        assert_eq!(wrap("你好 世界", 5), vec!["你好", "世界"]);
        assert_eq!(wrap("你好 世界", 9), vec!["你好 世界"]);
    }

    #[test]
    fn no_wrap_keeps_the_title_on_one_line() {
        assert_eq!(title_width(0, 1), 0);
        assert_eq!(title_width(0, 2), 0);
        assert_eq!(title_width(80, 1), 77);
        assert_eq!(title_width(80, 2), 76);
        assert_eq!(title_width(2, 4), 1);
    }
}
