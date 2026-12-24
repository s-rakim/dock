use crate::wins::wide;
use std::ffi::c_void;
use windows::{
    core::{w, PCWSTR},
    Win32::Networking::WinHttp::*,
};

/// No answer worth having is longer than this.
const LIMIT: usize = 512 * 1024;

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Option<Self> {
        (!h.is_null()).then_some(Handle(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// Fetches a page over HTTPS, through whatever proxy Windows uses. Blocks.
pub fn get(host: &str, path: &str) -> Option<String> {
    String::from_utf8(fetch(host, path, LIMIT)?).ok()
}

/// Fetches a file of no more than `limit` bytes. Redirects are followed, but
/// never to anything less than HTTPS.
pub fn download(url: &str, limit: usize) -> Option<Vec<u8>> {
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    fetch(host, &format!("/{path}"), limit)
}

fn fetch(host: &str, path: &str, limit: usize) -> Option<Vec<u8>> {
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Dock"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 8000, 8000).ok()?;
        let server = Handle::new(WinHttpConnect(session.0, &wide(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            &wide(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;

        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut _ as _),
            &mut size,
            std::ptr::null_mut(),
        )
        .ok()?;
        if status != 200 {
            return None;
        }
        let mut body = vec![];
        let mut chunk = [0u8; 8192];
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, chunk.as_mut_ptr() as _, chunk.len() as u32, &mut read).ok()?;
            if read == 0 {
                return Some(body);
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > limit {
                return None;
            }
        }
    }
}
