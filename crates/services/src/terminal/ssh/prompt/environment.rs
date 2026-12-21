use std::fmt::Write;
use tomato_core::ssh_terminal::environment::Environment;

pub(super) struct Transfer {
    pub(super) ready: String,
    pub(super) failed: String,
    pub(super) payload: Option<Vec<u8>>,
}

pub(super) fn prepare(config: &Environment, id: &str) -> Option<(String, Transfer)> {
    if !config.enabled || config.variables.is_empty() || config.validate().is_err() {
        return None;
    }
    let mut payload = String::new();
    for variable in &config.variables {
        let _ = write!(payload, "{}=", variable.name);
        for byte in variable.value.bytes() {
            let _ = write!(payload, "\\x{byte:02x}");
        }
        payload.push(';');
    }

    let (left, right) = id.split_at(id.len() / 2);
    let function = format!("__tomato_env_{id}");
    let bytes = payload.len();
    // Bash prints the read prompt after disabling terminal echo. Keep the marker split
    // in the command so echo from the shell cannot authorize sending the values.
    let command = format!(
        r#"{function}() {{ local payload entry key value failed=0 flags=$-; case $flags in *x*) set +x;; esac; \
if IFS= builtin read -rs -t 6 -N {bytes} -p '<r{left}''{right}>'$'\n' payload; then \
while [[ $payload == *';'* ]]; do entry=${{payload%%;*}}; payload=${{payload#*;}}; key=${{entry%%=*}}; \
if [[ $key =~ ^[a-zA-Z_][a-zA-Z_0-9]*$ ]] && builtin printf -v value '%b' "${{entry#*=}}" && \
builtin declare -gx -- "$key=$value" 2>/dev/null; then :; else failed=1; fi; done; \
[[ -z $payload ]] || failed=1; else failed=1; fi; \
case $flags in *x*) set -x;; esac; return "$failed"; }}; \
if {function}; then builtin unset -f {function}; builtin printf '<%s%s>\n' '{left}' '{right}'; \
else builtin unset -f {function}; builtin printf '<!%s%s>\n' '{left}' '{right}'; fi"#,
    )
    // The command itself must fit on one Readline input line.
    .replace("\\\n", "");
    Some((
        command,
        Transfer {
            ready: format!("<r{id}>"),
            failed: format!("<!{id}>"),
            payload: Some(payload.into_bytes()),
        },
    ))
}
