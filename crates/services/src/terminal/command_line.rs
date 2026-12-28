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

mod diagnostic;
pub use diagnostic::Diagnostic;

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
    let system = "你是 SSH 终端管理助手。根据用户需求生成一行 POSIX shell 命令。只返回命令本身，禁止调用工具、远程执行和连续操作。只读查询优先使用工具自身的查询选项和有限输出，例如 du -h -d 1 .、ps -eo pid,comm,%mem --sort=-%mem、docker logs --tail 100、journalctl -n 100 --no-pager。需要筛选时可用只读管道。避免提权、写文件、重定向和运行脚本。用户明确指定绝对路径时应保留。仅协助日常管理、排障和维护，拒绝生成入侵、漏洞利用或绕过安全控制的指令。";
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
            "ls /var/log/*.log",
            "ls -lah ~/Downloads",
            "du -sh .",
            "du -sh * | sort -hr",
            "du -h --max-depth=1 /data | sort -hr | head",
            "du -sh * 2>/dev/null | sort -hr",
            "cd /var/log && du -sh * | sort -hr",
            "pwd",
            "ps aux",
            "ps -ef",
            "ps -eo pid,comm,%mem --sort=-%mem | head -5",
            "date -u",
            "free -h",
            "lsblk -f",
            "uname -a",
            "uptime -p",
            "whoami",
            "ps aux --sort=pid",
            "cat '/var/log/application status.log'",
            "ls -l | head -n 10",
            "pwd && ls -lh; uptime || true",
            "/usr/bin/ls -lh '/var/log' && /bin/df -h",
            "tail -50 /var/log/server.log | grep -i 'error'",
            "journalctl -u nginx -n 30 --no-pager",
            "journalctl -xeu nginx --no-pager",
            "systemctl status nginx --no-pager",
            "systemctl --type=service list-units --all",
            "ip -br address show",
            "find /var/log -maxdepth 2 -name '*.log' -print",
            r"find . -type f -printf '%s %p\n' | sort -nr | head",
            r#"find . -type f -printf "%s %p\n" | sort -nr | head"#,
            r"find ./logs/*.log \( -mtime -7 -o -size +10M \) -print",
            r"df -h | awk '{print $1, $NF}'",
            r"awk -F: '{print $1}' /etc/group",
            "sed -n '3,20p' /var/log/server.log",
            "docker ps -a; docker logs --tail 50 nginx",
            "kubectl get pods -A -o wide",
            "git log -5 --oneline",
            "git diff --no-ext-diff --no-textconv --stat",
            "top -bn1 -o %MEM | head -n 15",
            "findmnt -T /var/log",
            "netstat -tulnp",
            "nvidia-smi --query-gpu=name,memory.used --format=csv",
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
            "du --files0-from=-",
            "ls && hostname other-host",
            "ls || hostname other-host",
            "du -sh *; sort -o report /var/log/server.log",
            "ls & date",
            "cd /var/log",
            "l* -l",
            "find * -print",
            "find . | head -n 10 *",
            "ls $(pwd)",
            "uptime; date --set=2000-01-01",
            "uptime > report",
            "uptime 2>/dev/null-fake",
            "date\nwhoami",
            "ls\t-l",
            "find /var/log -delete",
            "find . -type f -printf",
            r"find . -type f -printf '%s %p\n' -fprint report",
            r"find . -type f -fprintf report '%s %p\n'",
            "cat /var/log/server.log | tee report",
            "tail -f /var/log/server.log",
            "systemctl restart nginx",
            "journalctl --vacuum-time=1d",
            r#"awk '{print $1 > "report"}' /var/log/server.log"#,
            "sed -i 's/old/new/' report",
            "sed -n '1w report' report",
            "docker restart nginx",
            "docker logs --follow nginx",
            "kubectl delete pod fixture",
            "kubectl get pods -w",
            "git status && git checkout other",
            "git diff --output=report",
            "git diff -- --no-ext-diff --no-textconv",
            "git branch fixture -- --list",
            "nvidia-smi -pl 150",
            "uniq -- -input -output",
            "sort -o report /var/log/server.log",
            "printf -v changed hello",
            "cat \"$(pwd)\"",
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
