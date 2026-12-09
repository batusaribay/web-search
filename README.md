# web-search

A Rust CLI to search the web

![web-search in a terminal](preview.png)

## Why this exists

Search results live in a browser, wrapped in ads and scripts. This tool asks an
engine, normalizes the answers, and prints titles, URLs, and snippets as plain
text that pipes into `grep`, `jq`, or a reader.

The default backend is a small HTTP client. When an engine answers with a bot
check or builds results with JavaScript, `--backend obscura` runs the same
search through a real headless browser instead.

## How it works

The query comes from the arguments or from piped stdin. Each engine is fetched
over TLS with `ureq` and `rustls`, a request timeout, and an 8 MiB response cap.
DuckDuckGo HTML, Bing RSS, SearXNG JSON, and the Brave API are normalized into
one result shape. `auto` tries DuckDuckGo, then Brave when `BRAVE_API_KEY` is
set, then SearXNG when `--searx-url` or `SEARX_URL` is set, then Bing. `--limit`
is an upper bound because engines choose their own count. Titles and snippets
are cleaned and wrapped to the terminal width, falling back to `COLUMNS` and
then 80, and kept between 40 and 100 columns. `--no-wrap` keeps prose as
authored.

`--locale` sets the language and region sent to each engine: Bing `mkt`,
`setlang`, and `cc`, DuckDuckGo `kl`, SearXNG `language`, and Brave `search_lang`
and `country`. `tr` and `tr-TR` both work, and the same key can be set in the
config. The default is `en-US`, which matches the previous behavior.

`--read` fetches the selected page once and extracts article text with
`dom_smoothie`. If extraction is too small, it can retry through `r.jina.ai`
unless `--no-reader` is set. Output goes to stdout by default. On a terminal it
opens in `$PAGER`, or less when it is unset; `--no-pager` keeps stdout plain,
and `NO_PAGER` disables paging for a session. `--slow` prints at 1200
characters per minute. With `--read`, `--speak` reads the page aloud through a
local Piper voice (`en_GB-jenny_dioco-medium` by default); it needs an English
locale and cannot be combined with `--slow`.
The last result list is cached under `$XDG_CACHE_HOME/web-search`, so `-r 2` can
reopen a previous result.

`--backend obscura` shells out to `obscura fetch` and asks the rendered page for
its results with `--eval`. DuckDuckGo and Bing are supported; `auto` tries
DuckDuckGo, then Bing. Reading also happens in the rendered DOM: an `article`,
`main`, or `[role=main]` container is stripped of navigation and scripts, then
re-flowed to the terminal width.

## Usage

```text
web-search [OPTIONS] <QUERY>...

Options:
  -n, --limit <N>       Number of results (default: 5, max: 50)
  -e, --engine <NAME>   Search engine: auto, bing, ddg, searx, brave
  -r, --read <N|URL>    Print result n, or the URL, as plain text
      --no-reader       Do not retry client-side pages through r.jina.ai
      --no-pager        Print to stdout instead of the pager
      --slow            Print output at 1200 characters per minute
      --no-wrap         Do not wrap prose to the terminal width
      --speak           Read the --read page aloud with Piper
      --searx-url <URL> SearXNG base URL
      --backend <NAME>  Fetch backend: http or obscura [default: http]
      --obscura <PATH>  Obscura binary (default: obscura in PATH)
      --stealth         Pass --stealth to Obscura
      --locale <TAG>    Search language and region: tr, tr-TR (default: en-US)
      --json            Print results as JSON
      --urls            Print only the result URLs
  -t, --timeout <SECS>  Request timeout in seconds (default: 15)
  -v, --verbose         Print engine and timing to stderr
  -h, --help            Print help
  -V, --version         Print version
```

```bash
web-search rust async book
web-search --locale tr kedi maması
web-search -n 5 --urls "rust 2024 edition"
web-search --json "who invented unix" | jq -r '.[].url'
echo "tauri vs egui" | web-search -n 5
web-search -r 2 rust async book
web-search -r 2 --speak rust async book
web-search -r https://example.com/
web-search --backend obscura --stealth "site blocked plain clients"
```

## Config

`~/.config/web-search/config.toml`

```toml
limit = 5
engine = "auto"
backend = "http"
timeout = 15
locale = "en-US"

# Set to false to keep prose on one line.
# wrap = false

# searx_url = "https://searx.example.com"
```

## Installation

**Requirements:** Rust 1.88+ and `git`. The `obscura` backend additionally needs
the Obscura binary on `PATH`. `--speak` needs
[Piper 1.9+ with an English voice](https://github.com/batusaribay/tools#speech-setup).

```bash
cargo install --git https://github.com/batusaribay/web-search.git --locked
```

Obscura is optional. Install it from its
[releases](https://github.com/h4ckf0r0day/obscura/releases):

```bash
curl -LO https://github.com/h4ckf0r0day/obscura/releases/latest/download/obscura-x86_64-linux.tar.gz
tar xzf obscura-x86_64-linux.tar.gz
sudo install -m 755 obscura obscura-worker /usr/local/bin/
```

Keep `obscura` and `obscura-worker` together, because parallel scraping uses
both. macOS and Windows archives are published as well.

## License

This project is licensed under the [MIT License](LICENSE).
