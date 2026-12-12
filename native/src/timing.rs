use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

const RECORD_LIMIT: usize = 256 * 1024;
const READ_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Default)]
pub struct Reader {
    files: HashMap<PathBuf, Cursor>,
    turns: HashMap<String, u64>,
}

#[derive(Default)]
struct Cursor {
    offset: u64,
    changed: Option<SystemTime>,
    prefix: Vec<u8>,
    pending: Vec<u8>,
    oversized: bool,
}

impl Reader {
    pub fn read(&mut self, paths: HashSet<PathBuf>) -> Option<(f64, usize)> {
        if paths.len() != self.files.len()
            || paths.iter().any(|path| {
                self.files
                    .get(path)
                    .is_none_or(|cursor| replaced(path, cursor).unwrap_or(false))
            })
        {
            self.turns.clear();
            self.files = paths
                .into_iter()
                .map(|path| (path, Cursor::default()))
                .collect();
        }
        let mut budget = READ_LIMIT;
        for (path, cursor) in &mut self.files {
            let _ = cursor.read(path, &mut self.turns, &mut budget);
        }
        let count = self.turns.len();
        (count > 0).then(|| {
            (
                self.turns.values().map(|&value| value as f64).sum::<f64>() / count as f64 / 1000.0,
                count,
            )
        })
    }
}

fn replaced(path: &Path, cursor: &Cursor) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    if metadata.len() < cursor.offset {
        return Ok(true);
    }
    if Some(metadata.modified()?) == cursor.changed {
        return Ok(false);
    }
    let mut prefix = vec![0; cursor.prefix.len()];
    file.read_exact(&mut prefix)?;
    Ok(prefix != cursor.prefix || (metadata.len() == cursor.offset && cursor.changed.is_some()))
}

impl Cursor {
    fn read(
        &mut self,
        path: &Path,
        samples: &mut HashMap<String, u64>,
        budget: &mut u64,
    ) -> io::Result<()> {
        let mut file = File::open(path)?;
        let metadata = file.metadata()?;
        let size = metadata.len();
        self.prefix.clear();
        (&mut file).take(512).read_to_end(&mut self.prefix)?;
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::new(file.take(size.saturating_sub(self.offset).min(*budget)));
        loop {
            let buffer = reader.fill_buf()?;
            if buffer.is_empty() {
                break;
            }
            let newline = buffer.iter().position(|&byte| byte == b'\n');
            let end = newline.unwrap_or(buffer.len());
            if !self.oversized {
                self.oversized = self.pending.len() + end > RECORD_LIMIT;
                if !self.oversized {
                    self.pending.extend_from_slice(&buffer[..end]);
                }
            }
            let consumed = end + usize::from(newline.is_some());
            if newline.is_some() {
                if !self.oversized
                    && let Some((id, elapsed)) = parse(&self.pending)
                {
                    samples.entry(id).or_insert(elapsed);
                }
                self.pending.clear();
                self.oversized = false;
            }
            reader.consume(consumed);
            self.offset += consumed as u64;
            *budget -= consumed as u64;
        }
        self.changed = metadata.modified().ok();
        Ok(())
    }
}

fn parse(line: &[u8]) -> Option<(String, u64)> {
    if !line
        .get(..line.len().min(512))?
        .windows(13)
        .any(|word| word == b"task_complete")
    {
        return None;
    }
    let record: Value =
        serde_json::from_slice(line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line)).ok()?;
    let payload = &record["payload"];
    if record["type"] != "event_msg" || payload["type"] != "task_complete" {
        return None;
    }
    let number = |value: &Value| value.as_u64().or_else(|| value.as_str()?.parse().ok());
    let id = payload["turn_id"].as_str()?.trim();
    let elapsed = number(&payload["time_to_first_token_ms"])?;
    (!id.is_empty() && number(&payload["duration_ms"]).is_none_or(|duration| elapsed <= duration))
        .then(|| (id.to_owned(), elapsed))
}

#[test]
fn reads_completed_turns_once_across_files_and_append() {
    use std::{fs, io::Write};
    let root = std::env::temp_dir().join(format!("codex-timing-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let a = root.join("a.jsonl");
    let b = root.join("b.jsonl");
    let turn = |id, millis| {
        format!(
            "{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"task_complete\",\"turn_id\":\"{id}\",\"time_to_first_token_ms\":{millis},\"duration_ms\":4000}}}}"
        )
    };
    fs::write(&a, format!("{}\n{}", turn("one", 1000), turn("two", 3000))).unwrap();
    fs::write(
        &b,
        format!("{}\n{}\n", turn("one", 1000), turn("bad", 5000)),
    )
    .unwrap();
    let paths = HashSet::from([a.clone(), b.clone()]);
    let mut reader = Reader::default();
    assert_eq!(reader.read(paths.clone()), Some((1.0, 1)));
    fs::OpenOptions::new()
        .append(true)
        .open(a)
        .unwrap()
        .write_all(b"\n")
        .unwrap();
    assert_eq!(reader.read(paths), Some((2.0, 2)));
    fs::remove_dir_all(root).unwrap();
}
