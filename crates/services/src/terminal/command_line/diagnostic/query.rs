use super::options;

pub(super) fn read_only(program: &str, args: &[String]) -> bool {
    match program {
        "tree" => options(
            args,
            "aAdfFghilnpqrstuxJQX",
            "ILP",
            &["du", "dirsfirst", "noreport"],
            &["filelimit"],
            true,
        ),
        "tr" => options(
            args,
            "cdst",
            "",
            &["complement", "delete", "squeeze-repeats", "truncate-set1"],
            &[],
            true,
        ),
        "sed" => match args {
            [quiet, script, files @ ..]
                if matches!(quiet.as_str(), "-n" | "--quiet" | "--silent") =>
            {
                script.strip_suffix('p').is_some_and(|range| {
                    let line = |part: &str| {
                        part == "$"
                            || !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
                    };
                    range
                        .split_once(',')
                        .map_or_else(|| line(range), |(start, end)| line(start) && line(end))
                }) && files
                    .iter()
                    .all(|file| file == "-" || !file.starts_with('-'))
            }
            _ => false,
        },
        "awk" => awk(args),
        "mount" => {
            args.is_empty()
                || matches!(args, [flag] if matches!(flag.as_str(), "-l" | "--show-labels"))
        }
        "findmnt" => options(
            args,
            "aDdfiJlnPpruV",
            "oSTt",
            &[
                "all",
                "bytes",
                "df",
                "first-only",
                "json",
                "list",
                "noheadings",
                "pairs",
                "raw",
                "real",
            ],
            &["output", "source", "target", "types"],
            true,
        ),
        "lscpu" => options(
            args,
            "abBCJx",
            "ep",
            &["all", "bytes", "json"],
            &["extended", "parse", "output"],
            false,
        ),
        "lspci" => options(args, "bDkmmnPtvx", "ds", &[], &[], false),
        "lsusb" => options(args, "tvV", "ds", &[], &[], false),
        "lsmod" | "arch" | "nproc" | "groups" => args.is_empty(),
        "w" | "who" => options(args, "aHhilmpqrstuw", "", &[], &[], false),
        "last" => options(
            args,
            "aFipw",
            "n",
            &["fulltimes", "ip", "nohostname", "fullnames"],
            &["limit", "since", "until"],
            true,
        ),
        "vmstat" => options(
            args,
            "adsSmw",
            "",
            &["active", "disk", "disk-sum", "one-header", "stats", "wide"],
            &["unit"],
            false,
        ),
        "top" => {
            // Batch output needs an iteration count, so the SSH channel can finish.
            let rest = match args {
                [batch, rest @ ..] if batch == "-bn1" => rest,
                [batch, count, rest @ ..] if batch == "-b" && count == "-n1" => rest,
                [batch, count, one, rest @ ..] if batch == "-b" && count == "-n" && one == "1" => {
                    rest
                }
                _ => return false,
            };
            options(rest, "bHicS", "opuUw", &[], &[], false)
        }
        "netstat" => options(
            args,
            "46aCeginlprstuvwWx",
            "",
            &[
                "all",
                "listening",
                "numeric",
                "program",
                "route",
                "statistics",
                "tcp",
                "udp",
            ],
            &[],
            false,
        ),
        "lsof" => {
            options(args, "anPbltUi", "sucdp", &[], &[], true)
                || options(args, "anPbltU", "isucdp", &[], &[], true)
        }
        "nvidia-smi" => options(
            args,
            "Lq",
            "di",
            &["list-gpus", "query"],
            &["display", "id", "query-gpu", "query-compute-apps", "format"],
            false,
        ),
        "docker" | "podman" => containers(args),
        "kubectl" => kubernetes(args),
        "git" => git(args),
        _ => false,
    }
}

fn awk(args: &[String]) -> bool {
    let args = match args {
        [flag, _, rest @ ..] if flag == "-F" => rest,
        [flag, rest @ ..] if flag.starts_with("-F") => rest,
        _ => args,
    };
    let Some((script, files)) = args.split_first() else {
        return false;
    };
    let Some(body) = script
        .trim()
        .strip_prefix('{')
        .and_then(|body| body.strip_suffix('}'))
    else {
        return false;
    };
    let Some(fields) = body.trim().strip_prefix("print") else {
        return false;
    };
    (fields.is_empty()
        || fields.trim_start().len() < fields.len()
            && fields.split(',').all(|field| {
                let field = field.trim();
                matches!(field, "NF" | "NR" | "$NF")
                    || field.strip_prefix('$').is_some_and(|number| {
                        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
                    })
            }))
        && files.iter().all(|file| {
            file == "-" || !file.starts_with('-') && (!file.contains('=') || file.starts_with('/'))
        })
}

fn containers(args: &[String]) -> bool {
    let Some((action, args)) = args.split_first() else {
        return false;
    };
    match action.as_str() {
        "ps" | "images" => options(
            args,
            "aqs",
            "fn",
            &["all", "no-trunc", "quiet", "size", "digests"],
            &["filter", "format", "last", "limit"],
            true,
        ),
        "inspect" => options(args, "s", "f", &["size"], &["format", "type"], true),
        "logs" => options(
            args,
            "t",
            "n",
            &["timestamps", "details"],
            &["since", "until", "tail"],
            true,
        ),
        "stats" => {
            args.iter()
                .take_while(|arg| *arg != "--")
                .any(|arg| arg == "--no-stream")
                && options(
                    args,
                    "a",
                    "",
                    &["all", "no-stream", "no-trunc"],
                    &["format"],
                    true,
                )
        }
        "top" => options(
            args,
            "aAefFlHwx",
            "pouU",
            &[],
            &["sort", "pid", "format"],
            true,
        ),
        "info" | "version" => options(args, "", "f", &[], &["format"], false),
        _ => false,
    }
}

fn kubernetes(args: &[String]) -> bool {
    let Some((action, args)) = args.split_first() else {
        return false;
    };
    match action.as_str() {
        "get" | "describe" => options(
            args,
            "A",
            "nol",
            &[
                "all-namespaces",
                "no-headers",
                "show-labels",
                "ignore-not-found",
                "show-kind",
                "show-managed-fields",
            ],
            &[
                "field-selector",
                "selector",
                "namespace",
                "output",
                "sort-by",
                "request-timeout",
            ],
            true,
        ),
        "logs" => options(
            args,
            "p",
            "ncl",
            &["previous", "all-containers", "timestamps", "prefix"],
            &[
                "namespace",
                "container",
                "selector",
                "since",
                "since-time",
                "tail",
                "limit-bytes",
            ],
            true,
        ),
        "api-resources" | "version" => options(
            args,
            "",
            "o",
            &["client", "namespaced", "no-headers"],
            &["api-group", "output", "verbs"],
            false,
        ),
        _ => false,
    }
}

fn git(args: &[String]) -> bool {
    let Some((action, args)) = args
        .get(
            args.iter()
                .take_while(|arg| matches!(arg.as_str(), "--no-pager" | "--no-optional-locks"))
                .count()..,
        )
        .and_then(<[String]>::split_first)
    else {
        return false;
    };
    match action.as_str() {
        "status" => options(
            args,
            "sbz",
            "u",
            &[
                "short",
                "branch",
                "porcelain",
                "ignored",
                "untracked-files",
                "show-stash",
            ],
            &["porcelain", "ignored", "untracked-files"],
            true,
        ),
        "log" | "show" => {
            let args = if args.first().is_some_and(|arg| {
                arg.strip_prefix('-')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            }) {
                &args[1..]
            } else {
                args
            };
            options(
                args,
                "q",
                "n",
                &[
                    "oneline",
                    "graph",
                    "decorate",
                    "all",
                    "stat",
                    "name-only",
                    "name-status",
                    "no-patch",
                    "no-ext-diff",
                    "no-textconv",
                ],
                &[
                    "decorate",
                    "format",
                    "pretty",
                    "max-count",
                    "since",
                    "until",
                    "author",
                    "grep",
                    "stat",
                ],
                true,
            )
        }
        "diff" => {
            let [first, second, rest @ ..] = args else {
                return false;
            };
            let guards = (first.as_str(), second.as_str());
            matches!(
                guards,
                ("--no-ext-diff", "--no-textconv") | ("--no-textconv", "--no-ext-diff")
            ) && options(
                rest,
                "abwz",
                "U",
                &[
                    "stat",
                    "numstat",
                    "shortstat",
                    "name-only",
                    "name-status",
                    "cached",
                    "staged",
                    "no-ext-diff",
                    "no-textconv",
                ],
                &["stat", "diff-filter"],
                true,
            )
        }
        "branch" | "tag" => {
            args.is_empty()
                || args.first().is_some_and(|arg| arg == "--list")
                    && options(&args[1..], "v", "", &["verbose"], &["format", "sort"], true)
        }
        _ => false,
    }
}
