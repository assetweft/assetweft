use crate::workbench_service::WorkbenchService;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    ops::Range,
    path::Path,
};
use tauri::http::{Method, Request, Response, StatusCode, header};

pub(crate) const CHUNK_BYTES: u64 = 1024 * 1024;
const BUFFER_BYTES: usize = 64 * 1024;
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
    let Some((root, object, witness)) = source else {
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

    let mut witness = witness.borrow_mut();
    let ranged_witness = (status == StatusCode::PARTIAL_CONTENT).then_some(&mut *witness);
    match read_verified(root, &object.content_hash, total, range, ranged_witness) {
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

fn corrupt() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "CAS integrity check failed")
}

fn open_object(root: &Path, hash: &str, total: u64) -> io::Result<File> {
    let directory = root.join("objects");
    let path = directory.join(hash);
    if !fs::symlink_metadata(&directory)?.is_dir()
        || !fs::symlink_metadata(&path)?.is_file()
        || path.canonicalize()? != path
    {
        return Err(corrupt());
    }
    let file = File::open(&path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() != total {
        return Err(corrupt());
    }
    Ok(file)
}

fn private_witness(root: &Path) -> Option<File> {
    let file = tempfile::tempfile_in(root).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // tempfile 3.27.0 can suppress unlink errors on Unix (#142).
        if file.metadata().ok()?.nlink() != 0 {
            return None;
        }
    }
    Some(file)
}

fn read_verified(
    root: &Path,
    hash: &str,
    total: u64,
    range: Range<u64>,
    mut witness: Option<&mut Option<File>>,
) -> io::Result<Vec<u8>> {
    let mut file = open_object(root, hash, total)?;
    if let Some(slot) = witness.as_deref_mut()
        && let Some(verified) = slot.as_mut()
    {
        if let Some(result) = read_compared(&mut file, total, range.clone(), verified) {
            return result;
        }
        *slot = None;
        file = open_object(root, hash, total)?;
    }
    let mut candidate = witness.as_ref().and_then(|_| private_witness(root));
    let bytes = read_hashed(&mut file, hash, total, range, &mut candidate)?;
    if let Some(slot) = witness {
        *slot = candidate;
    }
    Ok(bytes)
}

fn read_hashed(
    file: &mut File,
    hash: &str,
    total: u64,
    range: Range<u64>,
    candidate: &mut Option<File>,
) -> io::Result<Vec<u8>> {
    let mut digest = Sha256::new();
    let bytes = read_range(file, total, range, |block| {
        digest.update(block);
        if let Some(copy) = candidate
            && copy.write_all(block).is_err()
        {
            *candidate = None;
        }
        Ok(())
    })?;
    let observed: String = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if observed != hash {
        return Err(corrupt());
    }
    Ok(bytes)
}

// A witness I/O failure requires a fresh SHA scan. A difference in bytes is a 409.
fn read_compared(
    file: &mut File,
    total: u64,
    range: Range<u64>,
    witness: &mut File,
) -> Option<io::Result<Vec<u8>>> {
    witness.rewind().ok()?;
    let mut reference = [0; BUFFER_BYTES];
    let mut witness_failed = false;
    let result = read_range(file, total, range, |block| {
        let expected = &mut reference[..block.len()];
        witness
            .read_exact(expected)
            .inspect_err(|_| witness_failed = true)?;
        if block != expected {
            return Err(corrupt());
        }
        Ok(())
    });
    (!witness_failed).then_some(result)
}

fn read_range(
    file: &mut File,
    total: u64,
    range: Range<u64>,
    mut verify: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity((range.end - range.start) as usize);
    let mut scratch = [0; BUFFER_BYTES];
    let mut offset = 0;
    while offset < total {
        let count = (total - offset).min(scratch.len() as u64) as usize;
        let block = &mut scratch[..count];
        file.read_exact(block)?;
        verify(block)?;
        let start = range.start.max(offset);
        let end = range.end.min(offset + count as u64);
        if start < end {
            bytes.extend_from_slice(&block[(start - offset) as usize..(end - offset) as usize]);
        }
        offset += count as u64;
    }
    if file.read(&mut scratch[..1])? != 0 {
        return Err(corrupt());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn witness_write_failure_keeps_verified_range() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture");
        let data = b"whole fixture";
        fs::write(&path, data).unwrap();
        let hash: String = Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut file = File::open(&path).unwrap();
        let read_only = dir.path().join("read-only");
        fs::write(&read_only, []).unwrap();
        let mut candidate = Some(File::open(read_only).unwrap());
        let bytes = read_hashed(&mut file, &hash, data.len() as u64, 0..5, &mut candidate).unwrap();
        assert_eq!(bytes, b"whole");
        assert!(candidate.is_none());
    }
}
