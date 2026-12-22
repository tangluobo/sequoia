use anyhow::{Result, ensure};
use tomato_core::ai_sql::settings::Settings;

pub const MAX_BYTES: usize = 8 * 1024;

fn validate_size(command: &str) -> Result<()> {
    ensure!(!command.trim().is_empty(), "请输入命令");
    ensure!(command.len() <= MAX_BYTES, "命令超过 8 KiB");
    Ok(())
}

pub fn validate(command: &str) -> Result<()> {
    validate_size(command)?;
    ensure!(
        !command.chars().any(char::is_control),
        "请输入一行命令，去除换行和控制字符"
    );
    Ok(())
}

/// A read-only host diagnostic suitable for execution on a separate SSH channel.
#[derive(Clone)]
pub struct Diagnostic(String);

impl Diagnostic {
    pub fn from_command(command: &str) -> Option<Self> {
        validate(command).ok()?;
        let mut words = command.split_ascii_whitespace();
        let (short, long, paths): (&str, &[&str], bool) = match words.next()? {
            "ls" => (
                "aAbCdFghHilLmnopqQrRsStUvx1",
                &[
                    "all",
                    "almost-all",
                    "human-readable",
                    "directory",
                    "reverse",
                ],
                true,
            ),
            "pwd" => ("LP", &["logical", "physical"], false),
            "df" => (
                "ahHiTkPm",
                &["all", "human-readable", "si", "inodes", "print-type"],
                true,
            ),
            "du" => (
                "achkLmsSx",
                &[
                    "all",
                    "human-readable",
                    "summarize",
                    "total",
                    "one-file-system",
                ],
                true,
            ),
            "ps" if matches!(words.clone().next(), Some("aux" | "ax" | "axu" | "auxww")) => {
                return (words.count() == 1).then(|| Self(command.into()));
            }
            "ps" => ("aAefFlwx", &[], false),
            "date" => ("uR", &["utc", "universal", "rfc-email", "iso-8601"], false),
            "free" => ("bhkmgltw", &["human", "wide", "total"], false),
            "hostname" | "whoami" => ("", &[], false),
            "id" => ("Ggnru", &["user", "group", "groups", "name", "real"], false),
            "lsblk" => (
                "abdfilmnprst",
                &["all", "bytes", "fs", "list", "nodeps", "paths"],
                false,
            ),
            "uname" => (
                "amnpsrvio",
                &["all", "kernel-name", "kernel-release", "machine"],
                false,
            ),
            "uptime" => ("ps", &["pretty", "since"], false),
            _ => return None,
        };
        let mut options = true;
        for word in words {
            if options && word == "--" && paths {
                options = false;
            } else if options && let Some(option) = word.strip_prefix('-') {
                let approved = if let Some(flag) = option.strip_prefix('-') {
                    long.contains(&flag)
                } else {
                    !option.is_empty() && option.chars().all(|flag| short.contains(flag))
                };
                if !approved {
                    return None;
                }
            } else if !paths
                || !word
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || "/._-+".contains(ch))
            {
                return None;
            }
        }
        Some(Self(command.into()))
    }

    pub(super) fn command(&self) -> &str {
        &self.0
    }
}

pub struct Broadcast(pub(super) String);

impl Broadcast {
    pub fn parse(text: &str) -> Result<Self> {
        validate_size(text)?;
        let mut input = String::with_capacity(text.len());
        for (index, line) in text.lines().enumerate() {
            ensure!(
                !line.chars().any(char::is_control),
                "请去除命令中的控制字符"
            );
            if index > 0 {
                input.push('\r');
            }
            input.push_str(line);
        }
        Ok(Self(input))
    }
}

pub async fn suggest(settings: Settings, prompt: String) -> Result<String> {
    ensure!(settings.configured(), "请先配置模型接口地址和模型");
    ensure!(
        !prompt.trim().is_empty() && prompt.len() <= MAX_BYTES,
        "需求为空或超过 8 KiB"
    );
    let system = "你是 SSH 终端管理助手。根据用户需求生成一行 POSIX shell 命令。只返回命令本身，禁止调用工具、远程执行和连续操作。只读查询优先使用工具自身的选项，避免不必要的管道和命令组合。用户明确指定绝对路径时应保留。仅协助日常管理、排障和维护，拒绝生成入侵、漏洞利用或绕过安全控制的指令。";
    let content = crate::ai_sql::completion(settings, system.into(), prompt).await?;
    parse_suggestion(&content)
}

fn parse_suggestion(content: &str) -> Result<String> {
    let text = content.trim();
    let command = if let Some(block) = text
        .strip_prefix("```")
        .and_then(|text| text.strip_suffix("```"))
    {
        block.split_once('\n').map_or(text, |(_, line)| line.trim())
    } else {
        text
    };
    validate(command)?;
    Ok(command.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_suggestions_require_one_text_line() -> Result<()> {
        assert_eq!(parse_suggestion("```sh\ndf -h\n```\n")?, "df -h");
        assert!(parse_suggestion("pwd\nwhoami").is_err());
        for input in ["", "  ", "ls\rwhoami", "ls\u{1b}[201~", "ls\0"] {
            assert!(validate(input).is_err());
        }
        assert!(validate(&"x".repeat(MAX_BYTES + 1)).is_err());
        assert!(validate("ls -l").is_ok());
        Ok(())
    }

    #[test]
    fn direct_diagnostics_accept_known_read_only_options_and_literal_paths() {
        for input in [
            "df -h",
            "df -hT /",
            "df --human-readable /data",
            "ls -lah",
            "ls -l /var/log /数据",
            "ls -l -- -notes",
            "du -sh .",
            "pwd",
            "ps aux",
            "ps -ef",
            "date -u",
            "free -h",
            "lsblk -f",
            "uname -a",
            "uptime -p",
            "whoami",
        ] {
            assert_eq!(
                Diagnostic::from_command(input)
                    .as_ref()
                    .map(Diagnostic::command),
                Some(input)
            );
        }
    }

    #[test]
    fn direct_diagnostics_reject_state_changes_and_shell_syntax() {
        for input in [
            "date --set=2000-01-01",
            "date 01010000",
            "hostname other-host",
            "df -h --unknown",
            "ps aux --sort=pid",
            "du --files0-from=-",
            "ls && date",
            "ls /var/log/*",
            "ls $(pwd)",
            "ls -l | head",
            "uptime; date",
            "uptime > report",
            "date\nwhoami",
            "ls\t-l",
            "printf hello",
        ] {
            assert!(Diagnostic::from_command(input).is_none(), "{input}");
        }
    }

    #[test]
    fn broadcast_accepts_multiline_text_with_unix_or_windows_endings() -> Result<()> {
        let batch = Broadcast::parse("pwd\r\n\n  ls -l\n\r\n")?;
        assert_eq!(batch.0, "pwd\r\r  ls -l\r");
        for input in ["\r\n\n", "pwd\rls", "pwd\nls\u{1b}[201~"] {
            assert!(Broadcast::parse(input).is_err());
        }
        assert!(Broadcast::parse(&"x".repeat(MAX_BYTES + 1)).is_err());
        Ok(())
    }
}
