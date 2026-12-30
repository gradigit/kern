//! Opt-in web images. Only the image worker calls WinHTTP. No browser,
//! file cache, cookie jar or automatic logon participates in a request.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::core::w;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

const MAX_RESPONSE: usize = 20 * 1024 * 1024;
const REQUEST_MS: i32 = 8_000;
const RESOURCE_LIMIT: Duration = Duration::from_secs(12);

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: this is the sole owner of a live synchronous handle.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

struct Url {
    host: Vec<u16>,
    resource: Vec<u16>,
    port: u16,
    flags: WINHTTP_OPEN_REQUEST_FLAGS,
}

fn parse(url: &str) -> Option<Url> {
    // Fragments stay client-side. Preserve escaped octets, notably %2F,
    // and the query. WinHTTP escapes the remaining characters on send.
    let url = url.split('#').next()?;
    if url.chars().any(char::is_control) {
        return None;
    }
    let mut wide: Vec<_> = url.encode_utf16().chain([0]).collect();
    let mut parts = URL_COMPONENTS {
        dwStructSize: size_of::<URL_COMPONENTS>() as u32,
        dwHostNameLength: u32::MAX,
        dwUrlPathLength: u32::MAX,
        dwExtraInfoLength: u32::MAX,
        ..Default::default()
    };
    // SAFETY: a terminated UTF-16 string and initialized structure. WinHTTP
    // returns pointers into wide. Copy the components before wide is dropped.
    if unsafe { WinHttpCrackUrl(wide.as_mut_ptr(), 0, 0, &mut parts) } == 0 {
        return None;
    }
    let part = |p: *const u16, len: u32| -> Option<&[u16]> {
        if len == 0 {
            return Some(&[]);
        }
        let start = (p as usize).checked_sub(wide.as_ptr() as usize)? / 2;
        wide.get(start..start.checked_add(len as usize)?)
    };
    if parts.nScheme != WINHTTP_INTERNET_SCHEME_HTTPS {
        return None;
    }
    let mut host = part(parts.lpszHostName, parts.dwHostNameLength)?.to_vec();
    if host.is_empty() {
        return None;
    }
    host.push(0);
    let mut resource = part(parts.lpszUrlPath, parts.dwUrlPathLength)?.to_vec();
    if resource.is_empty() {
        resource.push(u16::from(b'/'));
    }
    resource.extend_from_slice(part(parts.lpszExtraInfo, parts.dwExtraInfoLength)?);
    resource.push(0);
    Some(Url {
        host,
        resource,
        port: parts.nPort,
        flags: WINHTTP_FLAG_SECURE,
    })
}

fn header(request: &Handle, field: u32) -> Option<Option<String>> {
    let mut value = [0u16; 512];
    let mut size = size_of_val(&value) as u32;
    // SAFETY: a synchronous request with a sized output buffer in bytes.
    unsafe {
        if WinHttpQueryHeaders(
            request.0,
            field,
            null(),
            value.as_mut_ptr().cast(),
            &mut size,
            null_mut(),
        ) == 0
        {
            return (GetLastError() == ERROR_WINHTTP_HEADER_NOT_FOUND).then_some(None);
        }
    }
    Some(Some(
        String::from_utf16(value.get(..size as usize / 2)?).ok()?,
    ))
}

/// No error message contains a URL. A denied, expired or undecodable
/// request just leaves its Markdown alt text in the document.
pub(super) fn fetch(url: &str, active: impl Fn() -> bool) -> Option<Vec<u8>> {
    download(parse(url)?, active)
}

fn download(url: Url, active: impl Fn() -> bool) -> Option<Vec<u8>> {
    let start = Instant::now();
    let valid = || active() && start.elapsed() < RESOURCE_LIMIT;
    // SAFETY: strings and options live through their synchronous calls.
    // Handles drop in reverse acquisition order on every return path.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Kern"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, REQUEST_MS, REQUEST_MS, REQUEST_MS, REQUEST_MS) == 0 {
            return None;
        }
        let connection = Handle::new(WinHttpConnect(session.0, url.host.as_ptr(), url.port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            url.resource.as_ptr(),
            null(),
            null(),
            null(),
            url.flags,
        ))?;
        let disable = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        let redirects = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirects as *const u32).cast(),
            size_of_val(&redirects) as u32,
        ) == 0
            || WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_DISABLE_FEATURE,
                (&disable as *const u32).cast(),
                size_of_val(&disable) as u32,
            ) == 0
            || !valid()
            || WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || !valid()
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return None;
        }
        let status = header(&request, WINHTTP_QUERY_STATUS_CODE)??
            .parse::<u16>()
            .ok()?;
        if !(200..300).contains(&status) {
            return None;
        }
        if let Some(kind) = header(&request, WINHTTP_QUERY_CONTENT_TYPE)? {
            if !kind.trim().get(..6)?.eq_ignore_ascii_case("image/") {
                return None;
            }
        }
        let length = header(&request, WINHTTP_QUERY_CONTENT_LENGTH)?
            .map(|s| s.trim().parse::<usize>())
            .transpose()
            .ok()?;
        if length.is_some_and(|len| len > MAX_RESPONSE) {
            return None;
        }
        let mut data = Vec::with_capacity(length.unwrap_or(0));
        let mut buf = [0u8; 32 * 1024];
        while valid() {
            let mut read = 0;
            if WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
            ) == 0
                || !valid()
            {
                return None;
            }
            if read == 0 {
                return (!data.is_empty() && length.is_none_or(|len| data.len() == len))
                    .then_some(data);
            }
            if data.len() + read as usize > MAX_RESPONSE {
                return None;
            }
            data.extend_from_slice(buf.get(..read as usize)?);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn scheme_port_query_and_local_fragment() {
        let url = parse("https://example.com:8765/p%20q.png?a=%2F#here").unwrap();
        assert_eq!(url.port, 8765);
        assert_eq!(url.flags, WINHTTP_FLAG_SECURE);
        assert_eq!(String::from_utf16(&url.host).unwrap(), "example.com\0");
        assert_eq!(
            String::from_utf16(&url.resource).unwrap(),
            "/p%20q.png?a=%2F\0"
        );
        assert!(parse("ftp://example.com/f").is_none());
        assert!(parse("http://example.com/p.png").is_none());
        assert!(parse("Http://localhost:443/test.png").is_none());
        assert_eq!(
            parse("HTTPS://localhost:80/p.png").unwrap().flags,
            WINHTTP_FLAG_SECURE
        );
        assert!(parse("https://example.com/a\0b").is_none());
    }

    #[test]
    fn loopback_checks_actual_status_mime_size_and_body() {
        for (response, expected) in [
            (
                "200 OK\r\nContent-Type: IMAGE/PNG\r\nContent-Length: 3\r\n\r\nabc",
                true,
            ),
            ("200 OK\r\n\r\nabc", true),
            (
                "200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n",
                true,
            ),
            ("404 Not Found\r\nContent-Type: image/png\r\n\r\nabc", false),
            ("200 OK\r\nContent-Type: text/html\r\n\r\nabc", false),
            ("200 OK\r\nContent-Length: 20971521\r\n\r\nabc", false),
            ("200 OK\r\nContent-Length: 4\r\n\r\nabc", false),
        ] {
            let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            // Exercise response processing without a certificate or a
            // public network connection. Only this loopback fixture frames
            // the body without TLS. Production URLs always come from parse.
            let endpoint = server.local_addr().unwrap();
            assert!(fetch(&format!("http://{endpoint}/"), || true).is_none());
            let mut url = parse(&format!("https://{endpoint}/p%20q?a=%2F#anchor")).unwrap();
            url.flags = 0;
            let worker = std::thread::spawn(move || download(url, || true));
            server.set_nonblocking(true).unwrap();
            let start = Instant::now();
            let mut stream = loop {
                if let Ok((stream, _)) = server.accept() {
                    break stream;
                }
                assert!(!worker.is_finished() && start.elapsed() < RESOURCE_LIMIT);
                std::thread::sleep(Duration::from_millis(5));
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = [0; 1024];
            let len = stream.read(&mut request).unwrap();
            assert!(request[..len].starts_with(b"GET /p%20q?a=%2F HTTP/"));
            let headers = String::from_utf8_lossy(&request[..len]).to_ascii_lowercase();
            assert!(!headers.contains("cookie:") && !headers.contains("authorization:"));
            let _ = write!(stream, "HTTP/1.1 {response}");
            drop(stream);
            assert_eq!(worker.join().unwrap(), expected.then(|| b"abc".to_vec()));
        }
    }
}
