use crate::OwnedHandle;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    ptr::null,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::JobObjects::*;

#[derive(Debug, PartialEq)]
pub struct Window {
    pub remaining: f64,
    pub resets_at: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub struct Usage {
    pub plan: String,
    pub five_hours: Option<Window>,
    pub week: Option<Window>,
    pub credits: Option<u64>,
    pub credit_expiry: Option<u64>,
    pub tokens: Option<u64>,
}

pub fn preview_usage() -> Usage {
    use chrono::TimeZone;
    let fixed = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
    let reset = fixed
        .with_ymd_and_hms(2026, 8, 24, 11, 24, 0)
        .unwrap()
        .timestamp() as u64;
    Usage {
        plan: "pro".to_owned(),
        five_hours: None,
        week: Some(Window {
            remaining: 55.0,
            resets_at: Some(reset),
        }),
        credits: Some(2),
        credit_expiry: None,
        tokens: Some(5_590_000_000),
    }
}

fn parse(account: &Value, quotas: &Value, usage: &Value) -> Result<Usage, &'static str> {
    let account = &account["account"];
    if account["type"] != "chatgpt" {
        return Err("Codex 尚未登录 ChatGPT");
    }

    let legacy = &quotas["rateLimits"];
    let codex = &quotas["rateLimitsByLimitId"]["codex"];
    let plan = [codex, legacy, account]
        .into_iter()
        .filter_map(|item| item["planType"].as_str())
        .find(|plan| !plan.is_empty() && *plan != "unknown")
        .unwrap_or("ChatGPT")
        .to_owned();
    let reset_credits = &quotas["rateLimitResetCredits"];
    let credits = reset_credits["availableCount"].as_u64();
    let credit_expiry = credits.filter(|&n| n > 0).and_then(|_| {
        reset_credits["credits"]
            .as_array()?
            .iter()
            .filter(|credit| credit["status"] == "available")
            .filter_map(|credit| credit["expiresAt"].as_u64().filter(|&time| time > 0))
            .min()
    });
    let mut data = Usage {
        plan,
        five_hours: None,
        week: None,
        credits,
        credit_expiry,
        tokens: usage["summary"]["lifetimeTokens"].as_u64(),
    };
    for bucket in [legacy, codex] {
        for entry in [&bucket["primary"], &bucket["secondary"]] {
            let Some(used) = entry["usedPercent"]
                .as_f64()
                .filter(|used| (0.0..=100.0).contains(used))
            else {
                continue;
            };
            let window = Some(Window {
                remaining: 100.0 - used,
                resets_at: entry["resetsAt"].as_u64().filter(|time| *time > 0),
            });
            match entry["windowDurationMins"].as_u64() {
                Some(300) => data.five_hours = window,
                Some(10_080) => data.week = window,
                _ => {}
            }
        }
    }
    if data.five_hours.is_none() && data.week.is_none() && !legacy.is_object() && !codex.is_object()
    {
        return Err("Codex 未返回额度");
    }
    Ok(data)
}

fn cli() -> Option<PathBuf> {
    if let Some(path) = env::var_os("CODEX_CLI_PATH")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(path);
    }
    if let Some(root) = env::var_os("LOCALAPPDATA") {
        let folder = PathBuf::from(root).join("OpenAI/Codex/bin");
        if let Some((_, path)) = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|dir| dir.path().join("codex.exe"))
            .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
            .max()
        {
            return Some(path);
        }
    }
    None
}

struct Server {
    child: Child,
    _job: OwnedHandle,
    incoming: mpsc::Receiver<Value>,
    deadline: Instant,
    request_id: u64,
}

impl Server {
    fn send(&mut self, request: &Value) -> Result<(), &'static str> {
        let input = self
            .child
            .stdin
            .as_mut()
            .ok_or("Codex app-server 输入已关闭")?;
        writeln!(input, "{request}").map_err(|_| "无法写入 Codex app-server")
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, &'static str> {
        self.request_id += 1;
        self.send(&json!({"id":self.request_id,"method":method,"params":params}))?;
        loop {
            let line = self
                .incoming
                .recv_timeout(self.deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| "Codex app-server 未及时返回")?;
            if line["id"] == self.request_id {
                return line
                    .get("result")
                    .cloned()
                    .ok_or("Codex app-server 返回错误");
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn spawn_managed(command: &mut Command) -> Result<(Child, OwnedHandle), &'static str> {
    spawn_limited(command, None)
}

pub(crate) fn spawn_limited(
    command: &mut Command,
    memory: Option<usize>,
) -> Result<(Child, OwnedHandle), &'static str> {
    // The job belongs to the overlay. Windows terminates its members even
    // if the overlay is forced to exit while a request is in flight.
    let job = OwnedHandle::new(unsafe { CreateJobObjectW(null(), null()) })
        .ok_or("无法创建用量查询进程组")?;
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if let Some(memory) = memory {
        limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        limits.ProcessMemoryLimit = memory;
    }
    if unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err("无法配置用量查询进程组");
    }
    let mut child = command.spawn().map_err(|_| "无法启动 Codex app-server")?;
    if unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle()) } == 0 {
        let _ = child.kill();
        let _ = child.wait();
        return Err("无法将用量查询进程加入进程组");
    }
    Ok((child, job))
}

fn connect() -> Result<Server, &'static str> {
    let path = cli().ok_or("找不到桌面端的 Codex CLI")?;
    let (mut child, job) = spawn_managed(
        Command::new(path)
            .args(["app-server", "--listen", "stdio://"])
            .creation_flags(0x0800_0000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )?;
    let output = child.stdout.take().expect("piped stdout");
    let (sender, incoming) = mpsc::sync_channel(16);
    thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if let Ok(value) = serde_json::from_str(&line)
                && sender.send(value).is_err()
            {
                break;
            }
        }
    });
    let mut server = Server {
        child,
        _job: job,
        incoming,
        deadline: Instant::now() + Duration::from_secs(12),
        request_id: 0,
    };
    server.request(
        "initialize",
        json!({
            "clientInfo":{"name":"codex-usage-overlay-native","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true}
        }),
    )?;
    server.send(&json!({"method":"initialized","params":{}}))?;
    Ok(server)
}

pub fn read() -> Result<Usage, &'static str> {
    let mut server = connect()?;
    let account = server.request("account/read", json!({"refreshToken":false}))?;
    let quotas = server.request("account/rateLimits/read", json!({}))?;
    let usage = server
        .request("account/usage/read", json!({}))
        .unwrap_or(Value::Null);
    parse(&account, &quotas, &usage)
}

pub(crate) fn thread_list() -> Result<Value, &'static str> {
    connect().and_then(|mut server| {
        server.request("thread/list", json!({"limit":300,"useStateDbOnly":true}))
    })
}

pub fn read_context(
    titles: &[String],
    active: Option<&str>,
    timing: &mut crate::timing::Reader,
) -> std::collections::HashMap<String, crate::context::Summary> {
    let Ok(threads) = thread_list() else {
        return Default::default();
    };
    titles
        .iter()
        .filter_map(|title| {
            let value = if Some(title.as_str()) == active {
                crate::context::read_active(&threads, title, timing)
            } else {
                crate::context::read(&threads, title)
            }?;
            Some((title.clone(), value))
        })
        .collect()
}

pub fn daily_tokens() -> Result<String, &'static str> {
    let data = connect()?.request("account/usage/read", json!({}))?;
    Ok(crate::analytics::summarize(&data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_quota_windows_by_duration_across_protocol_versions() {
        let account = json!({"account":{"type":"chatgpt","planType":"plus"}});
        let quotas = json!({
            "rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":20}},
            "rateLimitsByLimitId":{"codex":{"primary":{"windowDurationMins":10080,"usedPercent":35,"resetsAt":1700000000}}},
            "rateLimitResetCredits":{"availableCount":0}
        });
        let usage = parse(
            &account,
            &quotas,
            &json!({"summary":{"lifetimeTokens":123}}),
        )
        .unwrap();
        assert_eq!(usage.five_hours.unwrap().remaining, 80.0);
        assert_eq!(usage.week.unwrap().remaining, 65.0);
        assert_eq!(usage.credits, Some(0));
        assert_eq!(usage.tokens, Some(123));
        assert!(parse(&Value::Null, &quotas, &Value::Null).is_err());
    }
}
