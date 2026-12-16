use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use serde_json::Value;
use std::{
    ffi::c_void,
    io,
    ptr::{null, null_mut},
    time::SystemTime,
};
use windows_sys::Win32::Networking::WinHttp::*;

struct Http(*mut c_void);

impl Http {
    fn new(handle: *mut c_void) -> io::Result<Self> {
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

#[derive(Debug)]
pub struct Signal {
    pub label: String,
    pub post_id: String,
    pub scheduled: bool,
}

impl Signal {
    pub fn source_url(&self) -> String {
        format!("https://x.com/thsottiaux/status/{}", self.post_id)
    }
}

pub fn read() -> io::Result<Option<Signal>> {
    let data = fetch()?;
    let now: DateTime<Utc> = SystemTime::now().into();
    Ok(parse(&data, now))
}

pub fn sample(now: DateTime<Utc>) -> Option<Signal> {
    let feed = serde_json::json!({"schemaVersion":1,"monitor":{"status":"ok"},
        "generatedAt":"2026-08-24T09:36:00+08:00","lastSuccessfulCheckAt":"2026-08-24T09:36:00+08:00",
        "events":[{"source":{"handle":"thsottiaux","postId":"2091688655828246890",
            "url":"https://x.com/thsottiaux/status/2091688655828246890"},
            "confidence":0.98,"kind":"reset_completed","resetType":"global",
            "announcedAt":"2026-08-24T08:46:51+08:00"}]});
    parse(&feed, now)
}

fn fetch() -> io::Result<Value> {
    const LIMIT: usize = 256 * 1024;
    unsafe {
        let session = Http::new(WinHttpOpen(
            crate::wide("CodexUsageOverlayNative").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, 3500, 3500, 3500, 3500) == 0 {
            return Err(io::Error::last_os_error());
        }
        let conn = Http::new(WinHttpConnect(
            session.0,
            crate::wide("didcodexreset.com").as_ptr(),
            443,
            0,
        ))?;
        let request = Http::new(WinHttpOpenRequest(
            conn.0,
            crate::wide("GET").as_ptr(),
            crate::wide("/api/status.json").as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let redirects = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&raw const redirects).cast(),
            4,
        ) == 0
            || WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut status = 0u32;
        let mut size = 4u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        if status != 200 {
            return Err(io::Error::other(format!("Radar HTTP {status}")));
        }
        let mut body = Vec::new();
        let mut chunk = [0u8; 8192];
        let start = std::time::Instant::now();
        loop {
            let mut received = 0;
            if WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut received,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            if received == 0 {
                return Ok(serde_json::from_slice(&body)?);
            }
            if body.len() + received as usize > LIMIT
                || start.elapsed() > std::time::Duration::from_secs(10)
            {
                return Err(io::Error::other("雷达数据超过读取限制"));
            }
            body.extend_from_slice(&chunk[..received as usize]);
        }
    }
}

fn timestamp(value: &Value) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(value.as_str()?).ok()
}

fn parse(feed: &Value, now: DateTime<Utc>) -> Option<Signal> {
    if feed["schemaVersion"] != 1 || feed["monitor"]["status"] != "ok" {
        return None;
    }
    let generated = timestamp(&feed["generatedAt"])?;
    let checked = timestamp(&feed["lastSuccessfulCheckAt"])?;
    if checked > generated
        || generated > now + TimeDelta::minutes(2)
        || checked < now - TimeDelta::minutes(30)
    {
        return None;
    }
    let signals = feed["events"].as_array()?;
    let best = signals
        .iter()
        .filter_map(|signal| {
            let confidence = signal["confidence"].as_f64()?;
            let source = &signal["source"];
            let post_id = source["postId"].as_str()?;
            if !(0.8..=1.0).contains(&confidence)
                || source["handle"] != "thsottiaux"
                || post_id.is_empty()
                || !post_id.bytes().all(|b| b.is_ascii_digit())
                || source["url"] != format!("https://x.com/thsottiaux/status/{post_id}")
            {
                return None;
            }
            let announced = timestamp(&signal["announcedAt"])?;
            if announced > generated {
                return None;
            }
            match signal["kind"].as_str()? {
                "reset_completed"
                    if announced.with_timezone(&crate::glass_ui::cst_offset()).date_naive()
                        == now.with_timezone(&crate::glass_ui::cst_offset()).date_naive() =>
                {
                    Some((
                        announced,
                        if signal["resetType"] == "banked" {
                            "Tibo 已发放重置券"
                        } else {
                            "今日已重置"
                        }
                        .to_owned(),
                        post_id.to_owned(),
                        false,
                    ))
                }
                "reset_scheduled" => {
                    let when = timestamp(&signal["effectiveAt"])?;
                    (when >= now && when <= now + TimeDelta::hours(48)).then(|| {
                        (
                            announced,
                            format!("Tibo 预告重置 {}", when.format("%m-%d %H:%M %:z")),
                            post_id.to_owned(),
                            true,
                        )
                    })
                }
                _ => None,
            }
        })
        .max_by_key(|(announced, _, _, _)| *announced)?;
    Some(Signal {
        label: best.1,
        post_id: best.2,
        scheduled: best.3,
    })
}

#[test]
fn radar_rejects_degraded_and_untrusted_signals() {
    let mut feed = serde_json::json!({"schemaVersion":1,"monitor":{"status":"ok"},
        "generatedAt":"2026-12-12T04:15:00Z","lastSuccessfulCheckAt":"2026-12-12T04:15:00Z",
        "events":[{"source":{"handle":"thsottiaux","postId":"12345","url":"https://x.com/thsottiaux/status/12345"},
            "confidence":0.98,"kind":"reset_completed","resetType":"global","announcedAt":"2026-12-12T04:12:00Z"}]});
    let now = timestamp(&serde_json::json!("2026-12-12T04:16:00Z"))
        .unwrap()
        .with_timezone(&Utc);
    assert_eq!(
        parse(&feed, now).map(|signal| signal.label).as_deref(),
        Some("今日已重置")
    );
    feed["events"][0]["source"]["url"] =
        Value::String("https://example.invalid/status/12345".into());
    assert!(parse(&feed, now).is_none());
    feed["monitor"]["status"] = Value::String("degraded".into());
    assert!(parse(&feed, now).is_none());
}
