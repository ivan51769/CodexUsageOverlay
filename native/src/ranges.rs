use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const WORKERS: u64 = 4;

pub struct Reply<R> {
    pub status: u32,
    pub content_range: Option<String>,
    pub body: R,
}

pub struct Cache {
    dir: PathBuf,
    size: u64,
    _lease: File,
}

impl Cache {
    pub fn open(root: &Path, identity: &str, size: u64) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let dir = root.join(identity);
        fs::create_dir_all(&dir)?;
        let lease = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(dir.join("lock"))?;
        Ok(Self {
            dir,
            size,
            _lease: lease,
        })
    }

    pub fn fetch<R: Read>(
        &self,
        request: impl Fn(u64, u64) -> io::Result<Reply<R>> + Sync,
    ) -> io::Result<()> {
        let parts = self.size.div_ceil(WORKERS);
        let deadline = Instant::now() + Duration::from_secs(900);
        std::thread::scope(|scope| {
            let readers = (0..WORKERS)
                .filter_map(|index| {
                    let start = index * parts;
                    let end = ((index + 1) * parts).min(self.size);
                    (start < end).then(|| {
                        let request = &request;
                        scope.spawn(move || self.fetch_piece(index, start, end, deadline, request))
                    })
                })
                .collect::<Vec<_>>();
            let mut error = None;
            for reader in readers {
                if let Err(failure) = reader
                    .join()
                    .map_err(|_| io::Error::other("分块下载未完成"))?
                    && (error.is_none() || failure.kind() == io::ErrorKind::Unsupported)
                {
                    error = Some(failure);
                }
            }
            error.map_or(Ok(()), Err)
        })
    }

    fn piece_path(&self, index: u64) -> PathBuf {
        self.dir.join(format!("part-{index}"))
    }

    fn fetch_piece<R: Read>(
        &self,
        index: u64,
        start: u64,
        end: u64,
        deadline: Instant,
        request: &impl Fn(u64, u64) -> io::Result<Reply<R>>,
    ) -> io::Result<()> {
        let path = self.piece_path(index);
        let mut file = OpenOptions::new().append(true).create(true).open(&path)?;
        let length = file.metadata()?.len();
        if length > end - start {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "暂存分块过长"));
        }
        let next = start + length;
        if next == end {
            return Ok(());
        }
        let reply = request(next, end - 1)?;
        if reply.status == 200 || reply.status == 416 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "源站不接受当前分块请求",
            ));
        }
        if reply.status != 206
            || reply.content_range.as_deref()
                != Some(format!("bytes {next}-{}/{}", end - 1, self.size).as_str())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "分块响应范围与请求不符",
            ));
        }
        let mut body = reply.body.take(end - next);
        let mut buffer = [0u8; 64 * 1024];
        loop {
            if Instant::now() >= deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "分块下载超时"));
            }
            let read = body.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])?;
        }
        file.sync_all()?;
        if body.limit() != 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "分块下载中断，可续传",
            ));
        }
        if body.into_inner().read(&mut buffer[..1])? != 0 {
            drop(file);
            fs::remove_file(path)?;
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "分块内容超过声明范围",
            ));
        }
        Ok(())
    }

    pub fn reader(&self) -> io::Result<impl Read> {
        let parts = self.size.div_ceil(WORKERS);
        let files = (0..WORKERS)
            .take_while(|index| index * parts < self.size)
            .map(|index| File::open(self.piece_path(index)))
            .collect::<io::Result<VecDeque<_>>>()?;
        Ok(Pieces(files))
    }

    pub fn discard(&self) {
        for index in 0..WORKERS {
            let _ = fs::remove_file(self.piece_path(index));
        }
    }
}

struct Pieces(VecDeque<File>);

impl Read for Pieces {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        while let Some(piece) = self.0.front_mut() {
            let count = piece.read(bytes)?;
            if count != 0 {
                return Ok(count);
            }
            self.0.pop_front();
        }
        Ok(0)
    }
}

#[test]
fn downloads_ranges_in_parallel_and_resumes_only_missing_bytes() {
    let root = std::env::temp_dir().join(format!("codex-ranges-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let cache = Cache::open(&root, "fixture", 16).unwrap();
    let barrier = std::sync::Barrier::new(4);
    let file = b"0123456789abcdef";
    let response = |start, end, count| Reply {
        status: 206,
        content_range: Some(format!("bytes {start}-{end}/16")),
        body: &file[start as usize..start as usize + count],
    };
    assert!(
        cache
            .fetch(|start, end| {
                barrier.wait();
                Ok(response(start, end, if start == 4 { 2 } else { 4 }))
            })
            .is_err()
    );
    cache
        .fetch(|start, end| {
            assert_eq!((start, end), (6, 7));
            Ok(response(start, end, 2))
        })
        .unwrap();
    let mut joined = Vec::new();
    cache.reader().unwrap().read_to_end(&mut joined).unwrap();
    assert_eq!(joined, file);
    cache.discard();
    drop(cache);
    fs::remove_file(root.join("fixture/lock")).unwrap();
    fs::remove_dir(root.join("fixture")).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn validates_real_winhttp_ranges_against_a_local_test_source() {
    use std::net::TcpListener;
    use windows_sys::Win32::Networking::WinHttp::WINHTTP_QUERY_CONTENT_RANGE;
    let server = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let url = url::Url::parse(&format!("http://{}/asset", server.local_addr().unwrap())).unwrap();
    let payload = b"0123456789abcdefghij";
    let source = std::thread::spawn(move || {
        for _ in 0..4 {
            let (mut stream, _) = server.accept().unwrap();
            let reader = std::io::BufReader::new(&mut stream);
            let request = std::io::BufRead::lines(reader)
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .find(|line| line.to_ascii_lowercase().starts_with("range:"))
                .unwrap();
            let (start, end) = request
                .split_once("bytes=")
                .unwrap()
                .1
                .split_once('-')
                .unwrap();
            let (start, end): (usize, usize) = (start.parse().unwrap(), end.parse().unwrap());
            write!(stream, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/20\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", end - start + 1).unwrap();
            stream.write_all(&payload[start..=end]).unwrap();
        }
    });
    let root = std::env::temp_dir().join(format!("codex-http-ranges-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let cache = Cache::open(&root, "fixture", payload.len() as u64).unwrap();
    cache
        .fetch(|start, end| {
            let headers = format!("Range: bytes={start}-{end}\r\n");
            let body = crate::http::request(
                &url,
                "GET",
                "CodexFixture",
                crate::http::Proxy::Direct,
                &headers,
                &[],
            )?;
            Ok(Reply {
                status: body.status,
                content_range: body.header(WINHTTP_QUERY_CONTENT_RANGE),
                body,
            })
        })
        .unwrap();
    source.join().unwrap();
    let mut actual = Vec::new();
    cache.reader().unwrap().read_to_end(&mut actual).unwrap();
    assert_eq!(actual, payload);
    cache.discard();
    drop(cache);
    fs::remove_file(root.join("fixture/lock")).unwrap();
    fs::remove_dir(root.join("fixture")).unwrap();
    fs::remove_dir(root).unwrap();
}
