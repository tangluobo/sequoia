//! Classify literal, read-only commands generated for an SSH session.
use super::validate;
mod query;

#[derive(Clone)]
pub struct Diagnostic(String);

impl Diagnostic {
    pub fn from_command(command: &str) -> Option<Self> {
        validate(command).ok()?;
        let commands = commands(command)?;
        let (last, preceding) = commands.split_last()?;
        (last.read_only()
            && preceding
                .iter()
                .all(|command| command.read_only() || command.changes_exec_directory()))
        .then(|| Self(command.into()))
    }

    pub(in crate::terminal) fn command(&self) -> &str {
        &self.0
    }
}

#[derive(Default)]
struct Command {
    words: Vec<String>,
    globs: Vec<usize>,
}

impl Command {
    fn push(&mut self, word: &mut Option<String>, glob: &mut bool) {
        if let Some(word) = word.take() {
            if std::mem::take(glob) {
                self.globs.push(self.words.len());
            }
            self.words.push(word);
        }
    }

    fn read_only(&self) -> bool {
        let Some((name, args)) = self.words.split_first() else {
            return false;
        };
        let program = name
            .strip_prefix("/usr/bin/")
            .or_else(|| name.strip_prefix("/bin/"))
            .or_else(|| name.strip_prefix("/usr/sbin/"))
            .or_else(|| name.strip_prefix("/sbin/"))
            .unwrap_or(name);
        // A bare glob can introduce a filename that begins with "-".
        // Only allow it for tools whose options cannot execute commands or write files.
        self.globs.iter().all(|&index| {
            let word = &self.words[index];
            index != 0
                && (matches!(program, "ls" | "du" | "wc" | "cat" | "echo")
                    || matches!(program, "find" | "grep" | "head" | "tail" | "stat")
                        && word
                            .split(['*', '?', '['])
                            .next()
                            .is_some_and(|prefix| !prefix.starts_with('-') && prefix.contains('/')))
        }) && read_only(program, args)
    }

    fn changes_exec_directory(&self) -> bool {
        self.globs.is_empty()
            && matches!(self.words.as_slice(), [cd, path]
                if cd == "cd" && (path.starts_with('/') || path == "." || path == ".." || path.starts_with("./") || path.starts_with("../")))
    }
}

fn commands(input: &str) -> Option<Vec<Command>> {
    let mut commands = Vec::new();
    let mut command = Command::default();
    let mut chars = input.chars().peekable();
    let mut word = None::<String>;
    let mut quote = None;
    let mut glob = false;
    while let Some(ch) = chars.next() {
        if let Some(delimiter) = quote {
            if ch == delimiter {
                quote = None;
            } else if delimiter == '\'' {
                word.as_mut()?.push(ch);
            } else if ch == '\\' {
                let escaped = chars.next_if(|next| matches!(next, '$' | '`' | '"' | '\\'));
                word.as_mut()?.push(escaped.unwrap_or(ch));
            } else if matches!(ch, '$' | '`' | '!') {
                return None;
            } else {
                word.as_mut()?.push(ch);
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                word.get_or_insert_with(String::new);
                quote = Some(ch);
            }
            '\\' => word.get_or_insert_with(String::new).push(chars.next()?),
            ' ' => command.push(&mut word, &mut glob),
            '>' => {
                // Keep a diagnostic's normal output routing available without
                // allowing writes to files or changes to another descriptor.
                let stderr = word.as_deref() == Some("2") && !glob;
                if stderr {
                    word = None;
                }
                command.push(&mut word, &mut glob);
                let target = if chars.next_if_eq(&'&').is_some() {
                    if !stderr {
                        return None;
                    }
                    "1"
                } else {
                    while chars.next_if_eq(&' ').is_some() {}
                    "/dev/null"
                };
                if !target.chars().all(|ch| chars.next_if_eq(&ch).is_some())
                    || chars
                        .peek()
                        .is_some_and(|ch| !matches!(ch, ' ' | '|' | '&' | ';'))
                    || command.words.is_empty()
                {
                    return None;
                }
            }
            '|' | '&' | ';' => {
                if ch == '&' && chars.next_if_eq(&'&').is_none() {
                    return None;
                }
                if ch == '|' {
                    chars.next_if_eq(&'|');
                }
                command.push(&mut word, &mut glob);
                commands.push(std::mem::take(&mut command));
            }
            '*' | '?' | '[' | ']' => {
                glob = true;
                word.get_or_insert_with(String::new).push(ch);
            }
            '~' if word.is_none() => {
                glob = true;
                word = Some(ch.into());
            }
            ch if ch.is_alphanumeric() || "/._-+=,:@%".contains(ch) => {
                word.get_or_insert_with(String::new).push(ch);
            }
            _ => return None,
        }
    }
    if quote.is_some() {
        return None;
    }
    command.push(&mut word, &mut glob);
    commands.push(command);
    Some(commands)
}

fn read_only(program: &str, args: &[String]) -> bool {
    match program {
        "true" | "false" => args.is_empty(),
        "ls" => options(
            args,
            "aAbBCdDfFgGhHiklLmNopqQrRsStuUvxXZ1",
            "ITw",
            &[
                "all",
                "almost-all",
                "human-readable",
                "directory",
                "reverse",
                "group-directories-first",
                "color",
                "classify",
            ],
            &[
                "sort",
                "time",
                "time-style",
                "color",
                "block-size",
                "ignore",
                "format",
            ],
            true,
        ),
        "pwd" => options(args, "LP", "", &["logical", "physical"], &[], false),
        "df" => options(
            args,
            "ahiHkPTm",
            "Btx",
            &[
                "all",
                "human-readable",
                "si",
                "inodes",
                "print-type",
                "output",
                "total",
            ],
            &["type", "exclude-type", "block-size", "output"],
            true,
        ),
        "du" => options(
            args,
            "achkHLmsSx",
            "Bdt",
            &[
                "all",
                "human-readable",
                "summarize",
                "total",
                "one-file-system",
                "apparent-size",
                "bytes",
                "inodes",
            ],
            &["block-size", "max-depth", "threshold", "exclude"],
            true,
        ),
        "ps" => {
            let flags = match args.first().map(String::as_str) {
                Some("aux" | "ax" | "axu" | "auxww") => &args[1..],
                _ => args,
            };
            options(
                flags,
                "aAefFlHwx",
                "pouUCgGt",
                &["forest", "no-headers", "headers"],
                &[
                    "sort", "pid", "ppid", "format", "user", "group", "cols", "width",
                ],
                false,
            )
        }
        "date" => {
            options(
                args,
                "uR",
                "d",
                &["utc", "universal", "rfc-email", "iso-8601"],
                &["date"],
                false,
            ) || matches!(args, [format] if format.starts_with('+'))
                || matches!(args, [utc, format] if matches!(utc.as_str(), "-u" | "--utc") && format.starts_with('+'))
        }
        "free" => options(
            args,
            "bhkmgltw",
            "",
            &["human", "wide", "total"],
            &[],
            false,
        ),
        "hostname" => options(
            args,
            "adfAilsI",
            "",
            &["fqdn", "short", "ip-address", "all-ip-addresses", "domain"],
            &[],
            false,
        ),
        "whoami" => args.is_empty(),
        "id" => options(
            args,
            "Ggnru",
            "",
            &["user", "group", "groups", "name", "real"],
            &[],
            true,
        ),
        "lsblk" => options(
            args,
            "abdfJilmnPprst",
            "o",
            &[
                "all",
                "bytes",
                "fs",
                "json",
                "list",
                "nodeps",
                "noheadings",
                "pairs",
                "paths",
                "raw",
            ],
            &["output"],
            true,
        ),
        "uname" => options(
            args,
            "amnpsrvio",
            "",
            &["all", "kernel-name", "kernel-release", "machine"],
            &[],
            false,
        ),
        "uptime" => options(args, "ps", "", &["pretty", "since"], &[], false),
        "cat" => options(
            args,
            "AbEnsTvu",
            "",
            &["number", "number-nonblank", "show-all"],
            &[],
            true,
        ),
        "head" | "tail" => {
            options(
                args,
                "qvz",
                "nc",
                &["quiet", "verbose"],
                &["lines", "bytes"],
                true,
            ) || args.first().is_some_and(|first| {
                first
                    .strip_prefix('-')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                    && options(
                        &args[1..],
                        "qvz",
                        "nc",
                        &["quiet", "verbose"],
                        &["lines", "bytes"],
                        true,
                    )
            })
        }
        "wc" => options(
            args,
            "clmLw",
            "",
            &["bytes", "chars", "lines", "words"],
            &[],
            true,
        ),
        "stat" => options(
            args,
            "fLt",
            "c",
            &["file-system", "dereference", "terse"],
            &["format", "printf"],
            true,
        ),
        "file" => options(
            args,
            "bLhin",
            "",
            &["brief", "mime", "mime-type", "mime-encoding"],
            &[],
            true,
        ),
        "readlink" | "realpath" => options(
            args,
            "efmqsvz",
            "",
            &["canonicalize", "quiet", "verbose"],
            &[],
            true,
        ),
        "grep" => options(
            args,
            "EFGPHIilLncqrsRvwxo",
            "eAamBCf",
            &[
                "color",
                "ignore-case",
                "line-number",
                "recursive",
                "invert-match",
                "count",
                "line-buffered",
                "word-regexp",
                "files-with-matches",
                "files-without-match",
                "only-matching",
                "null",
            ],
            &[
                "regexp",
                "after-context",
                "before-context",
                "context",
                "max-count",
                "include",
                "exclude",
                "exclude-dir",
                "file",
                "color",
            ],
            true,
        ),
        "sort" => options(
            args,
            "bcdfghimnrRsuVz",
            "kt",
            &[
                "unique",
                "reverse",
                "numeric-sort",
                "human-numeric-sort",
                "version-sort",
            ],
            &["key", "field-separator"],
            true,
        ),
        "uniq" => options(
            args,
            "cDdiu",
            "fsw",
            &["count", "repeated", "unique", "ignore-case"],
            &[],
            args.len() == 1,
        ),
        "cut" => options(
            args,
            "ns",
            "bcdf",
            &["only-delimited", "complement"],
            &["bytes", "characters", "delimiter", "fields"],
            true,
        ),
        "printf" => options(args, "", "", &[], &[], true),
        "echo" => true,
        "journalctl" => options(
            args,
            "bkeqrx",
            "unop",
            &[
                "no-pager",
                "no-hostname",
                "utc",
                "reverse",
                "list-boots",
                "disk-usage",
                "boot",
            ],
            &[
                "unit",
                "user-unit",
                "since",
                "until",
                "lines",
                "output",
                "priority",
                "boot",
                "grep",
            ],
            true,
        ),
        "systemctl" => systemctl(args),
        "ip" => ip(args),
        "ss" => options(
            args,
            "tulnpaeis46wxHO",
            "",
            &[
                "listening",
                "numeric",
                "summary",
                "tcp",
                "udp",
                "all",
                "processes",
            ],
            &[],
            true,
        ),
        "dmesg" => options(
            args,
            "HkTtx",
            "ls",
            &["human", "ctime", "notime", "decode", "kernel"],
            &["level", "facility", "since", "until"],
            false,
        ),
        "find" => find(args),
        _ => query::read_only(program, args),
    }
}

fn options(
    args: &[String],
    short: &str,
    short_values: &str,
    long: &[&str],
    long_values: &[&str],
    operands: bool,
) -> bool {
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if arg == "--" {
            return operands || args.next().is_none();
        }
        if let Some(option) = arg.strip_prefix("--") {
            let (key, value) = option
                .split_once('=')
                .map_or((option, None), |(key, value)| (key, Some(value)));
            if long.contains(&key) && (value.is_none() || long_values.contains(&key)) {
                continue;
            }
            if long_values.contains(&key) {
                if value.or_else(|| args.next()).is_none() {
                    return false;
                }
            } else {
                return false;
            }
        } else if let Some(flags) = arg.strip_prefix('-').filter(|flags| !flags.is_empty()) {
            let mut flags = flags.chars().peekable();
            while let Some(flag) = flags.next() {
                if short_values.contains(flag) {
                    if flags.peek().is_none() && args.next().is_none() {
                        return false;
                    }
                    break;
                }
                if !short.contains(flag) {
                    return false;
                }
            }
        } else if !operands {
            return false;
        }
    }
    true
}

fn systemctl(args: &[String]) -> bool {
    let flags = [
        "--no-pager",
        "--no-legend",
        "--plain",
        "--all",
        "--user",
        "--system",
        "--full",
        "--quiet",
        "-q",
        "-l",
    ];
    let option = |arg: &str| {
        flags.contains(&arg)
            || arg.starts_with("--type=")
            || arg.starts_with("--state=")
            || arg.starts_with("--property=")
    };
    let mut args = args.iter().map(String::as_str);
    let query = args.find(|arg| !option(arg));
    matches!(
        query,
        None | Some(
            "status"
                | "show"
                | "is-active"
                | "is-enabled"
                | "is-failed"
                | "list-units"
                | "list-unit-files"
                | "list-timers"
                | "list-sockets"
                | "list-dependencies"
                | "cat"
        )
    ) && args.all(|arg| !arg.starts_with('-') || arg == "--" || option(arg))
}

fn ip(args: &[String]) -> bool {
    let mut args = args.iter().map(String::as_str).skip_while(|arg| {
        matches!(
            *arg,
            "-4" | "-6" | "-br" | "-brief" | "-j" | "-json" | "-s" | "-c" | "-o"
        )
    });
    matches!(
        args.next(),
        Some("a" | "addr" | "address" | "l" | "link" | "r" | "route" | "neigh" | "rule")
    ) && matches!(args.next(), None | Some("show" | "list" | "sh" | "s" | "l"))
        && args.all(|arg| !arg.starts_with('-'))
}

fn find(args: &[String]) -> bool {
    let mut args = args
        .iter()
        .map(String::as_str)
        .skip_while(|arg| matches!(*arg, "-H" | "-L" | "-P"))
        .peekable();
    // Paths come before the predicates. Do not enable actions that execute or write.
    while args
        .peek()
        .is_some_and(|arg| !arg.starts_with('-') && !matches!(*arg, "!" | "(" | ")"))
    {
        args.next();
    }
    while let Some(predicate) = args.next() {
        match predicate {
            "-maxdepth" | "-mindepth" | "-type" | "-name" | "-iname" | "-path" | "-ipath"
            | "-size" | "-mtime" | "-mmin" | "-user" | "-group" | "-printf" | "-atime"
            | "-amin" | "-ctime" | "-cmin" | "-newer" | "-newermt" | "-regex" | "-iregex"
            | "-perm" | "-fstype" | "-inum" | "-samefile" => {
                if args.next().is_none() {
                    return false;
                }
            }
            "-print" | "-print0" | "-ls" | "-empty" | "-xdev" | "-mount" | "-not" | "-and"
            | "-or" | "-a" | "-o" | "!" | "(" | ")" | "-prune" | "-quit" => {}
            _ => return false,
        }
    }
    true
}
