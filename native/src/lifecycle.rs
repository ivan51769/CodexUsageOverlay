use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
};

pub struct Log {
    file: Option<PathBuf>,
    host: u32,
    origin: &'static str,
}

impl Log {
    pub fn new(host: u32, origin: &'static str) -> Self {
        let file = (!cfg!(test))
            .then(|| std::env::var_os("LOCALAPPDATA"))
            .flatten()
            .and_then(|local| {
                let directory = PathBuf::from(local).join("CodexUsageOverlayNative");
                fs::create_dir_all(&directory).ok()?;
                Some(directory.join("lifecycle.log"))
            });
        Self { file, host, origin }
    }

    pub fn event(&self, event: &'static str) {
        let Some(file) = &self.file else {
            return;
        };
        let rotate = fs::metadata(file).is_ok_and(|meta| meta.len() >= 32 * 1024);
        if let Ok(mut output) = OpenOptions::new()
            .write(true)
            .create(true)
            .append(!rotate)
            .truncate(rotate)
            .open(file)
        {
            let _ = writeln!(
                output,
                "{} pid={} host={} source={} event={event}",
                chrono::Utc::now().to_rfc3339(),
                std::process::id(),
                self.host,
                self.origin
            );
        }
    }
}
