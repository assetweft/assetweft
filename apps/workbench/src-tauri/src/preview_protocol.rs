use crate::workbench_service::WorkbenchService;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    ops::Range,
    path::Path,
};
use tauri::http::{Method, Request, Response, StatusCode, header};

pub(crate) const CHUNK_BYTES: u64 = 1024 * 1024;
const MIME: &str = "model/gltf-binary";
const APP_ORIGIN: &str = if cfg!(any(target_os = "windows", target_os = "android")) {
    "http://tauri.localhost"
} else {
    "tauri://localhost"
};

pub(crate) fn respond(service: &WorkbenchService, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let mut response = Response::builder()
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    let origin = request.headers().get(header::ORIGIN);
    if origin.is_some_and(|origin| origin != APP_ORIGIN) {
        return response.status(StatusCode::FORBIDDEN).body(vec![]).unwrap();
    }
    response = response
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, APP_ORIGIN)
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "Accept-Ranges, Content-Range",
        );
    let uri = request.uri();
    let source = (uri.scheme_str() == Some("assetweft")
        && uri.authority().is_some_and(|host| host == "localhost")
        && uri.query().is_none())
    .then(|| service.glb_source(uri.path().strip_prefix('/')?))
    .flatten();
    let Some((root, object)) = source else {
        return response.status(StatusCode::NOT_FOUND).body(vec![]).unwrap();
    };
    if request.method() == Method::OPTIONS {
        return response
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
            .status(StatusCode::NO_CONTENT)
            .body(vec![])
            .unwrap();
    }
    if request.method() != Method::GET {
        return response
            .header(header::ALLOW, "GET, OPTIONS")
            .status(StatusCode::METHOD_NOT_ALLOWED)
            .body(vec![])
            .unwrap();
    }
    let total = object.byte_length;
    response = response.header(header::ACCEPT_RANGES, "bytes");
    let mut ranges = request.headers().get_all(header::RANGE).iter();
    let (status, range) = if let Some(value) = ranges.next() {
        let requested = value
            .to_str()
            .ok()
            .and_then(|value| parse_range(value, total));
        let Some(range) = requested.filter(|_| ranges.next().is_none()) else {
            return response
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{total}"))
                .header(header::CONTENT_LENGTH, 0)
                .body(vec![])
                .unwrap();
        };
        response = response.header(
            header::CONTENT_RANGE,
            format!("bytes {}-{}/{total}", range.start, range.end - 1),
        );
        (StatusCode::PARTIAL_CONTENT, range)
    } else if total > CHUNK_BYTES {
        return response
            .status(StatusCode::PAYLOAD_TOO_LARGE)
            .body(vec![])
            .unwrap();
    } else {
        (StatusCode::OK, 0..total)
    };

    match read_verified(root, &object.content_hash, total, range) {
        Ok(bytes) => response
            .status(status)
            .header(header::CONTENT_TYPE, MIME)
            .header(header::CONTENT_LENGTH, bytes.len())
            .body(bytes)
            .unwrap(),
        Err(error) => {
            let status = match error.kind() {
                io::ErrorKind::NotFound => StatusCode::NOT_FOUND,
                io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => StatusCode::CONFLICT,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            let mut response = response.status(status).body(vec![]).unwrap();
            response.headers_mut().remove(header::CONTENT_RANGE);
            response
        }
    }
}

fn parse_range(value: &str, total: u64) -> Option<Range<u64>> {
    fn number(value: &str) -> Option<u64> {
        if value.bytes().all(|byte| byte.is_ascii_digit()) {
            value.parse().ok()
        } else {
            None
        }
    }
    let (unit, value) = value.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (start, end) = value.split_once('-')?;
    let (start, end) = if start.is_empty() {
        (total.saturating_sub(number(end)?), total)
    } else {
        let end = if end.is_empty() {
            total
        } else {
            number(end)?.saturating_add(1).min(total)
        };
        (number(start)?, end)
    };
    (start < end && end - start <= CHUNK_BYTES).then_some(start..end)
}

fn read_verified(root: &Path, hash: &str, total: u64, range: Range<u64>) -> io::Result<Vec<u8>> {
    let directory = root.join("objects");
    let path = directory.join(hash);
    let corrupt = || io::Error::new(io::ErrorKind::InvalidData, "CAS integrity check failed");
    if !fs::symlink_metadata(&directory)?.is_dir()
        || !fs::symlink_metadata(&path)?.is_file()
        || path.canonicalize()? != path
    {
        return Err(corrupt());
    }
    let mut file = File::open(&path)?;
    if file.metadata()?.len() != total {
        return Err(corrupt());
    }
    // #142: Hash the exact stream that supplies the response, retaining only the requested range.
    let mut digest = Sha256::new();
    let mut bytes = Vec::with_capacity((range.end - range.start) as usize);
    let mut scratch = [0; 64 * 1024];
    let mut offset = 0;
    while offset < total {
        let count = (total - offset).min(scratch.len() as u64) as usize;
        let block = &mut scratch[..count];
        file.read_exact(block)?;
        digest.update(&*block);
        let start = range.start.max(offset);
        let end = range.end.min(offset + count as u64);
        if start < end {
            bytes.extend_from_slice(&block[(start - offset) as usize..(end - offset) as usize]);
        }
        offset += count as u64;
    }
    let observed: String = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if observed != hash || file.read(&mut scratch[..1])? != 0 {
        return Err(corrupt());
    }
    Ok(bytes)
}
