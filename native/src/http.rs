use crate::wide;
use std::{
    ffi::c_void,
    io::{self, Read},
    ptr::{null, null_mut},
};
use url::Url;
use windows_sys::Win32::Networking::WinHttp::*;

pub enum Proxy<'a> {
    Direct,
    System,
    Named(&'a str),
}

struct Handle(*mut c_void);
impl Handle {
    fn new(value: *mut c_void) -> io::Result<Self> {
        if value.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(value))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

pub fn required_system_proxy(url: &Url) -> io::Result<String> {
    unsafe {
        let mut config: WINHTTP_CURRENT_USER_IE_PROXY_CONFIG = std::mem::zeroed();
        check(WinHttpGetIEProxyConfigForCurrentUser(&mut config))?;
        let auto_url = take_wide(config.lpszAutoConfigUrl);
        let proxy = take_wide(config.lpszProxy);
        let bypass = take_wide(config.lpszProxyBypass);
        let host = url.host_str().unwrap_or_default();
        if bypass.as_deref().is_some_and(|rules| bypasses(rules, host)) {
            return Err(io::Error::other("系统代理绕过此官网地址"));
        }
        if config.fAutoDetect != 0 || auto_url.is_some() {
            let session = Handle::new(WinHttpOpen(
                wide("CodexUsageOverlayNative").as_ptr(),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                null(),
                null(),
                0,
            ))?;
            check(WinHttpSetTimeouts(session.0, 3000, 3000, 3000, 4000))?;
            let auto_url = auto_url.map(wide);
            let mut options: WINHTTP_AUTOPROXY_OPTIONS = std::mem::zeroed();
            if config.fAutoDetect != 0 {
                options.dwFlags |= WINHTTP_AUTOPROXY_AUTO_DETECT;
                options.dwAutoDetectFlags =
                    WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A;
            }
            if let Some(auto_url) = &auto_url {
                options.dwFlags |= WINHTTP_AUTOPROXY_CONFIG_URL;
                options.lpszAutoConfigUrl = auto_url.as_ptr();
            }
            let mut info: WINHTTP_PROXY_INFO = std::mem::zeroed();
            if WinHttpGetProxyForUrl(
                session.0,
                wide(url.as_str()).as_ptr(),
                &mut options,
                &mut info,
            ) != 0
            {
                let server = take_wide(info.lpszProxy);
                let bypass = take_wide(info.lpszProxyBypass);
                if info.dwAccessType != WINHTTP_ACCESS_TYPE_NAMED_PROXY
                    || bypass.as_deref().is_some_and(|rules| bypasses(rules, host))
                {
                    return Err(io::Error::other("系统代理自动配置返回直连"));
                }
                return server
                    .and_then(|server| proxy_server(&server))
                    .ok_or_else(|| io::Error::other("系统代理地址不可用"));
            }
        }
        proxy
            .and_then(|server| proxy_server(&server))
            .ok_or_else(|| io::Error::other("系统未配置 HTTP 代理"))
    }
}

fn take_wide(pointer: *mut u16) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    unsafe {
        let mut len = 0;
        while *pointer.add(len) != 0 {
            len += 1;
        }
        let value = String::from_utf16_lossy(std::slice::from_raw_parts(pointer, len));
        windows_sys::Win32::Foundation::GlobalFree(pointer.cast());
        (!value.is_empty()).then_some(value)
    }
}

fn bypasses(rules: &str, host: &str) -> bool {
    rules.split([';', ',', ' ']).any(|rule| {
        let rule = rule.trim();
        rule.eq_ignore_ascii_case(host)
            || (rule == "<local>" && !host.contains('.'))
            || rule.strip_prefix('*').is_some_and(|suffix| {
                host.to_ascii_lowercase()
                    .ends_with(&suffix.to_ascii_lowercase())
            })
    })
}

pub fn proxy_server(value: &str) -> Option<String> {
    let value = value
        .split(';')
        .find_map(|entry| entry.strip_prefix("https="))
        .or_else(|| {
            value
                .split(';')
                .find_map(|entry| entry.strip_prefix("http="))
        })
        .or_else(|| value.split(';').find(|entry| !entry.contains('=')))?
        .trim();
    let value = value.split_whitespace().next()?;
    let url = Url::parse(&if value.contains("://") {
        value.to_owned()
    } else {
        format!("http://{value}")
    })
    .ok()?;
    if !["http", "https"].contains(&url.scheme())
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(format!(
        "{}:{}",
        url.host_str()?,
        url.port_or_known_default()?
    ))
}

pub struct Response {
    request: Handle,
    _connection: Handle,
    _session: Handle,
    pub status: u32,
}

impl Response {
    pub fn header(&self, header: u32) -> Option<String> {
        let mut size = 0;
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                header,
                null(),
                null_mut(),
                &mut size,
                null_mut(),
            );
        }
        if size == 0 || size > 32_768 {
            return None;
        }
        let mut value = vec![0u16; (size as usize).div_ceil(2)];
        if unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                header,
                null(),
                value.as_mut_ptr().cast(),
                &mut size,
                null_mut(),
            )
        } == 0
        {
            return None;
        }
        Some(
            String::from_utf16_lossy(&value[..size as usize / 2])
                .trim_end_matches('\0')
                .to_owned(),
        )
    }

    pub fn into_body(self, limit: usize) -> io::Result<Vec<u8>> {
        if self.status != 200 {
            return Err(io::Error::other(format!("HTTP {}", self.status)));
        }
        let mut bytes = Vec::new();
        self.take(limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(io::Error::other("响应超过大小限制"));
        }
        Ok(bytes)
    }
}

impl Read for Response {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let mut available = 0;
        check(unsafe { WinHttpQueryDataAvailable(self.request.0, &mut available) })?;
        if available == 0 {
            return Ok(0);
        }
        let mut read = 0;
        let size = buffer.len().min(available as usize) as u32;
        check(unsafe {
            WinHttpReadData(self.request.0, buffer.as_mut_ptr().cast(), size, &mut read)
        })?;
        Ok(read as usize)
    }
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn request(
    url: &Url,
    method: &str,
    user_agent: &str,
    proxy: Proxy<'_>,
    headers: &str,
    body: &[u8],
) -> io::Result<Response> {
    open(url, method, user_agent, proxy, headers, body, false)
}

pub fn store_payload(url: &Url) -> io::Result<Response> {
    store_payload_with_headers(url, "")
}

pub fn store_payload_with_headers(url: &Url, headers: &str) -> io::Result<Response> {
    if !crate::store::cdn(url) {
        return Err(io::Error::other("安装包 CDN 未获授权"));
    }
    open(
        url,
        "GET",
        "CodexUsageOverlayNative",
        Proxy::Direct,
        headers,
        &[],
        true,
    )
}

fn open(
    url: &Url,
    method: &str,
    user_agent: &str,
    proxy: Proxy<'_>,
    headers: &str,
    body: &[u8],
    store_payload: bool,
) -> io::Result<Response> {
    let secure = url.scheme() == "https";
    let loopback_fixture = cfg!(test)
        && url.scheme() == "http"
        && url.host_str() == Some("127.0.0.1")
        && url.port().is_some();
    let name = url
        .host_str()
        .filter(|_| {
            (secure || (store_payload && url.scheme() == "http") || loopback_fixture)
                && (url.port().is_none() || loopback_fixture)
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
        })
        .ok_or_else(|| io::Error::other("请求地址必须为 HTTPS 官方端点"))?;
    let path = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    };
    let (access, server) = match proxy {
        Proxy::Direct => (WINHTTP_ACCESS_TYPE_NO_PROXY, None),
        Proxy::System => (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None),
        Proxy::Named(server) => (WINHTTP_ACCESS_TYPE_NAMED_PROXY, Some(wide(server))),
    };
    unsafe {
        let session = Handle::new(WinHttpOpen(
            wide(user_agent).as_ptr(),
            access,
            server.as_ref().map_or(null(), |server| server.as_ptr()),
            null(),
            0,
        ))?;
        check(WinHttpSetTimeouts(session.0, 8000, 8000, 10000, 20000))?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            wide(name).as_ptr(),
            url.port().unwrap_or(if secure { 443 } else { 80 }),
            0,
        ))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            wide(method).as_ptr(),
            wide(path).as_ptr(),
            null(),
            null(),
            null(),
            if secure { WINHTTP_FLAG_SECURE } else { 0 },
        ))?;
        let receive_timeout = 20_000u32;
        check(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_RECEIVE_TIMEOUT,
            (&raw const receive_timeout).cast(),
            4,
        ))?;
        let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        check(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&raw const never).cast(),
            4,
        ))?;
        let flags = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        check(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&raw const flags).cast(),
            4,
        ))?;
        let headers = wide(headers);
        let bytes = u32::try_from(body.len()).map_err(io::Error::other)?;
        check(WinHttpSendRequest(
            request.0,
            headers.as_ptr(),
            (headers.len() - 1) as u32,
            if body.is_empty() {
                null()
            } else {
                body.as_ptr().cast()
            },
            bytes,
            bytes,
            0,
        ))?;
        check(WinHttpReceiveResponse(request.0, null_mut()))?;
        let mut status = 0u32;
        let mut size = 4;
        check(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ))?;
        Ok(Response {
            request,
            _connection: connection,
            _session: session,
            status,
        })
    }
}
