//! Read-only media requests. Re-evaluate the current grant on each range request.
use super::library::is_video;
use http_range::HttpRange;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Component, Path},
};
use tauri::http::{
    header::{ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE},
    Method, Request, Response,
};

const MAX_CHUNK: u64 = 1000 * 1024;

fn allowed(file: &Path, grant: &Path) -> bool {
    if !grant.is_absolute()
        || !file.is_absolute()
        || !is_video(file)
        || file.components().any(|c| matches!(c, Component::ParentDir))
    {
        return false;
    }
    // Reject paths outside the grant before any filesystem I/O (including UNC).
    if file == grant {
        return true;
    }
    if file.parent() != Some(grant) {
        return false;
    }
    if file
        .file_name()
        .is_some_and(|f| f.to_string_lossy().contains(':'))
    {
        return false;
    }
    match (file.canonicalize(), grant.canonicalize()) {
        (Ok(target), Ok(root)) => target.parent() == Some(root.as_path()) && is_video(&target),
        _ => false,
    }
}

pub(super) fn serve_scoped(
    request: &Request<Vec<u8>>,
    grant: &Path,
    only: Option<&Path>,
) -> Response<Vec<u8>> {
    let fail = |code| Response::builder().status(code).body(Vec::new()).unwrap();
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return fail(405);
    }
    let Some(uri) = request.uri().path().strip_prefix('/') else {
        return fail(400);
    };
    let Ok(decoded) = percent_encoding::percent_decode_str(uri).decode_utf8() else {
        return fail(400);
    };
    let path = Path::new(decoded.as_ref());
    if only.is_some_and(|current| path != current) || !allowed(path, grant) {
        return fail(403);
    }
    let Ok(mut file) = fs::File::open(path) else {
        return fail(404);
    };
    let Ok(info) = file.metadata() else {
        return fail(404);
    };
    if !info.is_file() {
        return fail(403);
    }
    let len = info.len();
    let mut response = Response::builder()
        .header(
            CONTENT_TYPE,
            if decoded.to_ascii_lowercase().ends_with(".webm") {
                "video/webm"
            } else {
                "video/mp4"
            },
        )
        .header(ACCEPT_RANGES, "bytes")
        .header(CACHE_CONTROL, "no-store")
        .header("X-Content-Type-Options", "nosniff");
    if request.method() == Method::HEAD {
        return response
            .header(CONTENT_LENGTH, len)
            .body(Vec::new())
            .unwrap();
    }
    let (start, length) = if let Some(raw) = request.headers().get(RANGE) {
        let range = HttpRange::parse_bytes(raw.as_bytes(), len)
            .ok()
            .and_then(|ranges| ranges.first().copied());
        let Some(range) = range.filter(|r| r.start < len && r.length > 0) else {
            return response
                .status(416)
                .header(CONTENT_RANGE, format!("bytes */{len}"))
                .body(Vec::new())
                .unwrap();
        };
        (range.start, range.length.min(MAX_CHUNK))
    } else {
        (0, len.min(MAX_CHUNK))
    };
    if request.headers().contains_key(RANGE) || length < len {
        response = response.status(206).header(
            CONTENT_RANGE,
            format!("bytes {start}-{}/{len}", start + length - 1),
        );
    }
    let mut body = vec![0; length as usize];
    if file.seek(SeekFrom::Start(start)).is_err() || file.read_exact(&mut body).is_err() {
        return fail(500);
    }
    response.header(CONTENT_LENGTH, length).body(body).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

    fn serve(request: &Request<Vec<u8>>, grant: &Path) -> Response<Vec<u8>> {
        serve_scoped(request, grant, None)
    }

    fn request(path: &Path) -> Request<Vec<u8>> {
        Request::builder()
            .uri(format!(
                "vkmedia://localhost/{}",
                utf8_percent_encode(path.to_str().unwrap(), NON_ALPHANUMERIC)
            ))
            .header(RANGE, "bytes=1-3")
            .body(vec![])
            .unwrap()
    }

    #[test]
    fn range_requests_are_bounded_and_invalid_intervals_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("video.mp4");
        fs::File::create(&path)
            .unwrap()
            .set_len(2 * MAX_CHUNK)
            .unwrap();
        let mut req = request(&path);
        req.headers_mut().insert(RANGE, "bytes=0-".parse().unwrap());
        let reply = serve(&req, &path);
        assert_eq!(reply.status(), 206);
        assert_eq!(reply.body().len(), MAX_CHUNK as usize);
        req.headers_mut()
            .insert(RANGE, "bytes=-12".parse().unwrap());
        assert_eq!(serve(&req, &path).body().len(), 12);
        req.headers_mut()
            .insert(RANGE, "bytes=99999999-".parse().unwrap());
        assert_eq!(serve(&req, &path).status(), 416);
        *req.method_mut() = Method::HEAD;
        assert!(serve(&req, &path).body().is_empty());
    }

    #[test]
    fn a_file_grant_only_serves_that_file_and_a_folder_only_serves_direct_media_children() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("早操 #1%.mp4");
        let other = dir.path().join("other.webm");
        let text = dir.path().join("private.txt");
        let child = dir.path().join("sub");
        fs::create_dir(&child).unwrap();
        let nested = child.join("child.mp4");
        for path in [&first, &other, &text, &nested] {
            fs::write(path, b"012345").unwrap();
        }
        let reply = serve(&request(&first), &first);
        assert_eq!(reply.status(), 206);
        assert_eq!(reply.headers()[CONTENT_RANGE], "bytes 1-3/6");
        assert_eq!(reply.body(), b"123");
        assert_eq!(serve(&request(&other), &first).status(), 403);
        assert_eq!(serve(&request(&first), dir.path()).status(), 206);
        assert_eq!(serve(&request(&other), dir.path()).status(), 206);
        assert_eq!(
            serve_scoped(&request(&first), dir.path(), Some(&first)).status(),
            206
        );
        assert_eq!(
            serve_scoped(&request(&other), dir.path(), Some(&first)).status(),
            403
        );
        for path in [&text, &nested] {
            assert_eq!(serve(&request(path), dir.path()).status(), 403);
        }
        let outside = dir.path().join("..").join("private.mp4");
        assert_eq!(serve(&request(&outside), dir.path()).status(), 403);
        assert_eq!(serve(&request(&first), Path::new("")).status(), 403);
    }
}
