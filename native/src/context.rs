use serde_json::Value;
use std::{
    env,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

#[derive(Debug, PartialEq)]
pub struct Context {
    used: u64,
    capacity: u64,
    timestamp: chrono::DateTime<chrono::FixedOffset>,
    totals: Option<Totals>,
}

#[derive(Debug, PartialEq)]
struct Totals {
    tokens: u64,
    uncached: u64,
    cache: u64,
    output: u64,
}

#[derive(Default)]
pub struct Summary {
    context: Option<Context>,
    state: Option<Activity>,
    timing: Option<(f64, usize)>,
}

impl Summary {
    pub fn preview() -> Self {
        let context = Context::parse(br#"{"timestamp":"2026-12-01T00:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"model_context_window":128000,"last_token_usage":{"total_tokens":32000},"total_token_usage":{"total_tokens":1234567,"input_tokens":1000000,"cached_input_tokens":650000,"output_tokens":234567}}}}"#);
        Self {
            context,
            state: Some(Activity::Done),
            timing: Some((2.5, 4)),
        }
    }

    pub fn sidebar(&self, stage: u8) -> Option<String> {
        let context = self.context.as_ref()?;
        let percent = 100.0 * context.used as f64 / context.capacity as f64;
        let mut label = format!("{:.0}%", percent.min(100.0));
        if stage >= 1 {
            label = format!("已 {label} · 余 {:.0}%", (100.0 - percent).max(0.0));
        }
        if stage >= 2
            && let Some(total) = &context.totals
        {
            label.push_str(&format!(
                "\n入 {}K · 缓 {}K",
                total.uncached.div_ceil(1000),
                total.cache.div_ceil(1000)
            ));
        }
        Some(label)
    }

    pub fn label(&self) -> String {
        let state = self.state.as_ref().map(|state| match state {
            Activity::Running => "进行中",
            Activity::Done => "已完成",
            Activity::Interrupted => "已中断",
        });
        let context = self.context.as_ref().map(Context::label);
        match (state, context) {
            (Some(state), Some(context)) => format!("{state}  |  {context}"),
            (Some(state), None) => state.to_owned(),
            (None, Some(context)) => context,
            (None, None) => String::new(),
        }
    }

    pub fn details(&self) -> String {
        let grouped = |value: u64| {
            let digits = value.to_string();
            digits
                .char_indices()
                .fold(String::new(), |mut result, (index, digit)| {
                    if index > 0 && (digits.len() - index).is_multiple_of(3) {
                        result.push(',');
                    }
                    result.push(digit);
                    result
                })
        };
        let usage = self.context.as_ref().and_then(|context| context.totals.as_ref())
            .map_or_else(|| "本会话累计数据暂不可用".to_owned(), |totals| {
                let input = totals.uncached + totals.cache;
                let ratio = if input == 0 { "—".to_owned() } else { format!("{:.0}%", totals.cache as f64 / input as f64 * 100.0) };
                format!("本会话 Token　{}\r\n缓存命中　{}\r\n未缓存输入　{}\r\n缓存读取　{}\r\n输出　{}", grouped(totals.tokens), ratio, grouped(totals.uncached), grouped(totals.cache), grouped(totals.output))
            });
        let timing = self.timing.map_or_else(
            || "暂无计时记录".to_owned(),
            |(seconds, turns)| format!("{seconds:.1}s（{turns} 轮）"),
        );
        format!("{usage}\r\n首 Token 平均　{timing}")
    }
}

enum Activity {
    Running,
    Done,
    Interrupted,
}

fn activity(line: &[u8]) -> Option<Activity> {
    let record: Value = serde_json::from_slice(line).ok()?;
    let payload = &record["payload"];
    match (record["type"].as_str()?, payload["type"].as_str()?) {
        ("event_msg", "task_complete" | "turn_completed") => Some(Activity::Done),
        ("event_msg", "turn_aborted") => Some(Activity::Interrupted),
        ("event_msg", "task_started" | "turn_started" | "user_message") => Some(Activity::Running),
        ("response_item", "message")
            if payload["role"] == "assistant"
                && (payload["phase"] == "final_answer"
                    || payload["channel"] == "final"
                    || payload["channel"] == "final_answer") =>
        {
            Some(Activity::Done)
        }
        _ => None,
    }
}

impl Context {
    fn parse(line: &[u8]) -> Option<Self> {
        let line: Value = serde_json::from_slice(line).ok()?;
        if line["type"] != "event_msg" || line["payload"]["type"] != "token_count" {
            return None;
        }
        let timestamp = chrono::DateTime::parse_from_rfc3339(line["timestamp"].as_str()?).ok()?;
        let info = &line["payload"]["info"];
        let used = info["last_token_usage"]["total_tokens"].as_u64()?;
        let capacity = info["model_context_window"].as_u64()?;
        if capacity == 0 || used == 0 || used > capacity.saturating_mul(100) {
            return None;
        }
        let total = &info["total_token_usage"];
        let totals = (|| {
            let input = total["input_tokens"].as_u64()?;
            let cache = total["cached_input_tokens"].as_u64()?;
            Some(Totals {
                tokens: total["total_tokens"].as_u64()?,
                uncached: input.checked_sub(cache)?,
                cache,
                output: total["output_tokens"].as_u64()?,
            })
        })();
        Some(Self {
            used,
            capacity,
            timestamp,
            totals,
        })
    }

    pub fn label(&self) -> String {
        let usage = 100.0 * self.used as f64 / self.capacity as f64;
        let now: chrono::DateTime<chrono::Utc> = SystemTime::now().into();
        let prefix = if now.signed_duration_since(self.timestamp).num_minutes() >= 15 {
            "上次记录 · "
        } else {
            ""
        };
        let mut label = format!("{prefix}上下文 {:.0}%", usage.min(100.0));
        if let Some(total) = &self.totals {
            let input = total.cache + total.uncached;
            let cache_rate = if input > 0 {
                format!("{:.0}%", 100.0 * total.cache as f64 / input as f64)
            } else {
                "—".to_owned()
            };
            label.push_str(&format!(
                "  |  会话 Token {}  |  缓存命中 {cache_rate}",
                total.tokens
            ));
        }
        label
    }
}

pub fn canonical_title(title: &str) -> Option<&str> {
    let title = title
        .trim()
        .strip_suffix(" - ChatGPT")
        .unwrap_or(title.trim())
        .trim();
    (!title.is_empty()
        && !["ChatGPT", "Codex", "Settings", "设置", "Plugins", "插件"]
            .iter()
            .any(|v| title.eq_ignore_ascii_case(v)))
    .then_some(title)
}

fn matched_paths<'a>(threads: &'a Value, title: &str) -> Option<Vec<&'a str>> {
    let mut id = None;
    let mut paths = Vec::new();
    for thread in threads["data"].as_array()? {
        if thread["name"]
            .as_str()
            .is_none_or(|name| name.trim() != title)
        {
            continue;
        }
        let current_id = thread["id"].as_str().filter(|id| !id.is_empty())?;
        if id.is_some_and(|previous| previous != current_id) {
            return None;
        }
        id = Some(current_id);
        if let Some(path) = thread["path"].as_str() {
            paths.push(path);
        }
    }
    (!paths.is_empty()).then_some(paths)
}

fn sessions_root() -> Option<PathBuf> {
    let home = env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(|root| PathBuf::from(root).join(".codex")))?;
    Some(home.join("sessions"))
}

pub fn read(threads: &Value, title: &str) -> Option<Summary> {
    read_from(&sessions_root()?, threads, title, SystemTime::now())
}

pub fn read_active(
    threads: &Value,
    title: &str,
    timing: &mut crate::timing::Reader,
) -> Option<Summary> {
    let mut summary = read(threads, title)?;
    let root = sessions_root()?.canonicalize().ok()?;
    let paths = matched_paths(threads, canonical_title(title)?)?
        .into_iter()
        .filter_map(|path| Path::new(path).canonicalize().ok())
        .filter(|path| {
            path.starts_with(&root)
                && path
                    .extension()
                    .is_some_and(|extension| extension == "jsonl")
        })
        .collect();
    summary.timing = timing.read(paths);
    Some(summary)
}

#[cfg(test)]
pub(crate) fn probe_indexed_path(path: &str) -> Option<bool> {
    let root = sessions_root()?.canonicalize().ok()?;
    let path = Path::new(path).canonicalize().ok()?;
    if !path.starts_with(root) || path.extension()?.to_str()? != "jsonl" {
        return None;
    }
    Some(
        tail(&path)
            .ok()
            .flatten()
            .is_some_and(|summary| summary.context.is_some()),
    )
}

fn read_from(root: &Path, threads: &Value, title: &str, now: SystemTime) -> Option<Summary> {
    let root = root.canonicalize().ok()?;
    let paths = matched_paths(threads, canonical_title(title)?)?;
    let mut recent = paths
        .into_iter()
        .filter_map(|path| {
            let path = Path::new(path).canonicalize().ok()?;
            if !path.starts_with(&root) || path.extension()?.to_str()? != "jsonl" {
                return None;
            }
            let metadata = path.metadata().ok()?;
            let changed = metadata.modified().ok()?;
            if !metadata.is_file() || now.duration_since(changed).ok()? > Duration::from_secs(3600)
            {
                return None;
            }
            Some((changed, path))
        })
        .collect::<Vec<_>>();
    recent.sort_unstable();
    recent
        .into_iter()
        .rev()
        .find_map(|(_, path)| tail(&path).ok().flatten())
}

fn tail(path: &Path) -> std::io::Result<Option<Summary>> {
    const MAX_BYTES: u64 = 512 * 1024;
    let mut file = File::open(path)?;
    let from = file.metadata()?.len().saturating_sub(MAX_BYTES);
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::with_capacity(MAX_BYTES as usize);
    file.take(MAX_BYTES).read_to_end(&mut bytes)?;
    let start = if from == 0 {
        0
    } else {
        bytes
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |index| index + 1)
    };
    let mut summary = Summary::default();
    for line in bytes[start..].rsplit(|&b| b == b'\n') {
        if summary.context.is_none() && line.windows(13).any(|value| value == b"\"token_count\"") {
            summary.context = Context::parse(line);
        }
        if summary.state.is_none()
            && [b"event_msg".as_slice(), b"response_item".as_slice()]
                .iter()
                .any(|tag| line.windows(tag.len()).any(|prefix| &prefix == tag))
        {
            summary.state = activity(line);
        }
        if summary.state.is_some() && summary.context.is_some() {
            break;
        }
    }
    Ok((summary.state.is_some() || summary.context.is_some()).then_some(summary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rejects_ambiguous_session_and_invalid_cache_values() {
        let threads = json!({"data":[{"name":"same","id":"first","path":"first.jsonl"},
            {"name":"same","id":"second","path":"second.jsonl"}]});
        assert!(matched_paths(&threads, "same").is_none());
        let signal = Context::parse(br#"{"timestamp":"2026-12-01T00:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{
            "model_context_window":100,"last_token_usage":{"total_tokens":40},
            "total_token_usage":{"total_tokens":50,"input_tokens":30,"cached_input_tokens":40,"output_tokens":20}}}}"#).unwrap();
        assert_eq!(signal.label(), "上次记录 · 上下文 40%");
        assert!(canonical_title("  Settings - ChatGPT ").is_none());
        assert!(matches!(
            activity(br#"{"type":"event_msg","payload":{"type":"turn_aborted"}}"#),
            Some(Activity::Interrupted)
        ));
        assert!(
            activity(
                br#"{"type":"event_msg","payload":{"type":"message","text":"task_complete"}}"#
            )
            .is_none()
        );
    }
}
