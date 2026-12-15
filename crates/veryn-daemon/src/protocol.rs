//! Wire format: one request frame and one response frame per connection.
//!
//! ```text
//! frame   = magic "VRYN" | version u16 LE | kind u8 | length u32 LE | payload
//! analyze = flags u8 (1 pretty, 2 coverage, 4 threads given) | threads u64 LE | root path bytes
//! error   = code u8 (the CLI exit code: 1 runtime, 64 usage; 76 protocol) | UTF-8 message
//! ```
//!
//! A shutdown request has an empty payload, and an ok response's payload is the
//! document. Every length is checked against a cap before any payload byte is read, and
//! the payload buffer grows with the bytes that actually arrive, so a hostile length
//! cannot make the reader allocate. Hand-rolled because the format is five fields; a
//! serialization dependency would be larger than this file.

use std::{
    ffi::OsString,
    io::{self, Read, Write},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
};

/// First four bytes of every frame.
pub const MAGIC: [u8; 4] = *b"VRYN";
/// The only protocol version this build speaks. Any other is refused.
pub const VERSION: u16 = 1;
/// A request is a few flags and a path.
pub const MAX_REQUEST_BYTES: u32 = 1 << 20;
/// A document for a very large project still fits; beyond this the daemon answers with
/// an error instead of a document.
pub const MAX_RESPONSE_BYTES: u32 = 1 << 30;

const HEADER_BYTES: usize = 11;
const KIND_ANALYZE: u8 = 1;
const KIND_SHUTDOWN: u8 = 2;
const KIND_OK: u8 = 3;
const KIND_ERR: u8 = 4;
const FLAG_PRETTY: u8 = 1;
const FLAG_COVERAGE: u8 = 2;
const FLAG_THREADS: u8 = 4;

/// The CLI's `--format json` with or without `--pretty`. The text formats are rendered
/// inside the CLI binary and are not available to the daemon yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Json,
    JsonPretty,
}

/// `veryn analyze <root> --format json` with its options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Analyze {
    pub root: PathBuf,
    pub format: Format,
    /// The CLI's `--coverage`: always answer with the project report.
    pub coverage: bool,
    /// The CLI's `--threads`. `None` uses the machine's available parallelism.
    pub threads: Option<usize>,
}

/// What a client may ask for. One per connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Capture the root afresh, analyze it cold, and answer with the document.
    Analyze(Analyze),
    /// Stop accepting, finish requests already being served, and exit.
    Shutdown,
}

/// The discriminant is the wire code. `Runtime` and `Usage` are the CLI's exit codes
/// for the same failures; `Protocol` (sysexits `EX_PROTOCOL`) has no CLI counterpart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ErrorKind {
    Runtime = 1,
    Usage = 64,
    Protocol = 76,
}

/// The daemon's one answer to a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    /// The document, byte for byte what the CLI writes to stdout. Empty for a shutdown.
    Ok(Vec<u8>),
    /// No document. For a failed analysis the message is the text the CLI prints
    /// after `veryn: ` on stderr.
    Err { kind: ErrorKind, message: String },
}

/// Why a frame could not be read or written. The daemon sends the display text of
/// a read failure back to the peer as an [`ErrorKind::Protocol`] error.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    /// The stream failed, timed out, or ended inside a frame.
    #[error("i/o failure: {0}")]
    Io(#[from] io::Error),
    /// The first four bytes are not [`MAGIC`]: the peer speaks something else.
    #[error("bad magic")]
    Magic,
    /// A version other than [`VERSION`]. Nothing after it in the header is trusted.
    #[error("unsupported protocol version {0}")]
    Version(u16),
    /// The declared (or, when writing, actual) payload is over the cap for its
    /// direction. Decided from the header alone; the payload is never read.
    #[error("frame of {len} bytes exceeds the {max}-byte limit")]
    TooLarge { len: u64, max: u32 },
    /// A kind this side does not accept: unknown, or a response where a request
    /// belongs and the reverse.
    #[error("unexpected frame kind {0}")]
    Kind(u8),
    /// A well-framed payload that does not decode.
    #[error("malformed frame: {0}")]
    Malformed(&'static str),
}

fn write_frame(
    writer: &mut impl Write,
    kind: u8,
    payload: &[u8],
    max: u32,
) -> Result<(), FrameError> {
    let too_large = || FrameError::TooLarge {
        len: payload.len() as u64,
        max,
    };
    let len = u32::try_from(payload.len()).map_err(|_| too_large())?;
    if len > max {
        return Err(too_large());
    }
    // The header and the payload go out separately: joining them would copy the
    // payload, which doubles the peak memory of a large document.
    let mut header = [0; HEADER_BYTES];
    header[..4].copy_from_slice(&MAGIC);
    header[4..6].copy_from_slice(&VERSION.to_le_bytes());
    header[6] = kind;
    header[7..].copy_from_slice(&len.to_le_bytes());
    writer.write_all(&header)?;
    writer.write_all(payload)?;
    writer.flush()?;
    Ok(())
}

fn read_frame(reader: &mut impl Read, max: u32) -> Result<(u8, Vec<u8>), FrameError> {
    let mut header = [0; HEADER_BYTES];
    reader.read_exact(&mut header)?;
    let [m0, m1, m2, m3, v0, v1, kind, l0, l1, l2, l3] = header;
    // Magic and version come first: a peer speaking another version may lay out the
    // rest of its header differently.
    if [m0, m1, m2, m3] != MAGIC {
        return Err(FrameError::Magic);
    }
    let version = u16::from_le_bytes([v0, v1]);
    if version != VERSION {
        return Err(FrameError::Version(version));
    }
    let len = u32::from_le_bytes([l0, l1, l2, l3]);
    if len > max {
        return Err(FrameError::TooLarge {
            len: len.into(),
            max,
        });
    }
    let mut payload = Vec::new();
    reader.take(len.into()).read_to_end(&mut payload)?;
    if payload.len() as u64 != u64::from(len) {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
    }
    Ok((kind, payload))
}

/// Writes one request frame. A root too long for [`MAX_REQUEST_BYTES`] is refused
/// before any byte is written.
pub fn write_request(writer: &mut impl Write, request: &Request) -> Result<(), FrameError> {
    match request {
        Request::Shutdown => write_frame(writer, KIND_SHUTDOWN, &[], MAX_REQUEST_BYTES),
        Request::Analyze(analyze) => {
            let mut flags = 0;
            if analyze.format == Format::JsonPretty {
                flags |= FLAG_PRETTY;
            }
            if analyze.coverage {
                flags |= FLAG_COVERAGE;
            }
            if analyze.threads.is_some() {
                flags |= FLAG_THREADS;
            }
            let threads = analyze.threads.unwrap_or(0) as u64;
            let mut payload = vec![flags];
            payload.extend_from_slice(&threads.to_le_bytes());
            payload.extend_from_slice(analyze.root.as_os_str().as_bytes());
            write_frame(writer, KIND_ANALYZE, &payload, MAX_REQUEST_BYTES)
        }
    }
}

/// Reads one request frame, allocating no more than the bytes that arrive.
pub fn read_request(reader: &mut impl Read) -> Result<Request, FrameError> {
    let (kind, payload) = read_frame(reader, MAX_REQUEST_BYTES)?;
    match kind {
        KIND_SHUTDOWN if payload.is_empty() => Ok(Request::Shutdown),
        KIND_SHUTDOWN => Err(FrameError::Malformed("shutdown carries no payload")),
        KIND_ANALYZE => {
            let Some((&flags, rest)) = payload.split_first() else {
                return Err(FrameError::Malformed("analyze request is too short"));
            };
            let Some((threads, root)) = rest.split_first_chunk::<8>() else {
                return Err(FrameError::Malformed("analyze request is too short"));
            };
            if flags & !(FLAG_PRETTY | FLAG_COVERAGE | FLAG_THREADS) != 0 {
                return Err(FrameError::Malformed("unknown analyze flag"));
            }
            let threads = u64::from_le_bytes(*threads);
            let threads = if flags & FLAG_THREADS != 0 {
                // A count that does not fit is not a count any driver supports; saturating
                // keeps it an invalid-threads answer instead of a framing one.
                Some(usize::try_from(threads).unwrap_or(usize::MAX))
            } else if threads == 0 {
                None
            } else {
                return Err(FrameError::Malformed("thread count without its flag"));
            };
            Ok(Request::Analyze(Analyze {
                root: PathBuf::from(OsString::from_vec(root.to_vec())),
                format: if flags & FLAG_PRETTY != 0 {
                    Format::JsonPretty
                } else {
                    Format::Json
                },
                coverage: flags & FLAG_COVERAGE != 0,
                threads,
            }))
        }
        other => Err(FrameError::Kind(other)),
    }
}

/// Writes one response frame. A document over [`MAX_RESPONSE_BYTES`] is refused with
/// [`FrameError::TooLarge`] before any byte is written.
pub fn write_response(writer: &mut impl Write, response: &Response) -> Result<(), FrameError> {
    write_response_capped(writer, response, MAX_RESPONSE_BYTES)
}

/// [`write_response`] with the cap chosen by the caller, so that the daemon's answer
/// to an oversized document can be tested without building a gigabyte.
pub(crate) fn write_response_capped(
    writer: &mut impl Write,
    response: &Response,
    max: u32,
) -> Result<(), FrameError> {
    match response {
        Response::Ok(document) => write_frame(writer, KIND_OK, document, max),
        Response::Err { kind, message } => {
            let mut payload = vec![*kind as u8];
            payload.extend_from_slice(message.as_bytes());
            write_frame(writer, KIND_ERR, &payload, max)
        }
    }
}

/// Reads one response frame, allocating no more than the bytes that arrive.
pub fn read_response(reader: &mut impl Read) -> Result<Response, FrameError> {
    let (kind, payload) = read_frame(reader, MAX_RESPONSE_BYTES)?;
    match kind {
        KIND_OK => Ok(Response::Ok(payload)),
        KIND_ERR => {
            let Some((&code, message)) = payload.split_first() else {
                return Err(FrameError::Malformed("error response is too short"));
            };
            let kind = match code {
                1 => ErrorKind::Runtime,
                64 => ErrorKind::Usage,
                76 => ErrorKind::Protocol,
                _ => return Err(FrameError::Malformed("unknown error code")),
            };
            let message = String::from_utf8(message.to_vec())
                .map_err(|_| FrameError::Malformed("error message is not UTF-8"))?;
            Ok(Response::Err { kind, message })
        }
        other => Err(FrameError::Kind(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze(threads: Option<usize>) -> Request {
        Request::Analyze(Analyze {
            root: PathBuf::from(OsString::from_vec(b"/r\xff/x".to_vec())),
            format: Format::JsonPretty,
            coverage: true,
            threads,
        })
    }

    #[test]
    fn requests_and_responses_round_trip() {
        for request in [
            analyze(None),
            analyze(Some(0)),
            analyze(Some(7)),
            Request::Shutdown,
        ] {
            let mut bytes = Vec::new();
            write_request(&mut bytes, &request).unwrap();
            assert_eq!(read_request(&mut &bytes[..]).unwrap(), request);
        }
        for response in [
            Response::Ok(Vec::new()),
            Response::Ok(b"{}\n".to_vec()),
            Response::Err {
                kind: ErrorKind::Usage,
                message: "né".to_owned(),
            },
        ] {
            let mut bytes = Vec::new();
            write_response(&mut bytes, &response).unwrap();
            assert_eq!(read_response(&mut &bytes[..]).unwrap(), response);
        }
    }

    fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        write_frame(&mut bytes, kind, payload, u32::MAX).unwrap();
        bytes
    }

    #[test]
    fn every_malformed_frame_is_a_typed_error() {
        let request = |bytes: &[u8]| read_request(&mut &bytes[..]).unwrap_err();
        let response = |bytes: &[u8]| read_response(&mut &bytes[..]).unwrap_err();
        let good = frame(KIND_SHUTDOWN, &[]);

        // Every strict prefix of a frame is a short read, never a panic or a request.
        let full = frame(KIND_ANALYZE, &[0, 0, 0, 0, 0, 0, 0, 0, 0, b'/']);
        for cut in 0..full.len() {
            assert!(matches!(request(&full[..cut]), FrameError::Io(_)), "{cut}");
        }
        let mut bad = good.clone();
        bad[0] = b'X';
        assert!(matches!(request(&bad), FrameError::Magic));
        let mut bad = good.clone();
        bad[4] = 2;
        assert!(matches!(request(&bad), FrameError::Version(2)));
        // The length is refused from the header alone: no payload follows it here.
        let mut bad = good.clone();
        bad[7..].copy_from_slice(&(MAX_REQUEST_BYTES + 1).to_le_bytes());
        assert!(matches!(request(&bad), FrameError::TooLarge { .. }));
        let mut bad = frame(KIND_OK, &[]);
        bad[7..].copy_from_slice(&(MAX_RESPONSE_BYTES + 1).to_le_bytes());
        assert!(matches!(response(&bad), FrameError::TooLarge { .. }));

        assert!(matches!(
            request(&frame(KIND_OK, &[])),
            FrameError::Kind(KIND_OK)
        ));
        assert!(matches!(request(&frame(99, &[])), FrameError::Kind(99)));
        assert!(matches!(response(&good), FrameError::Kind(KIND_SHUTDOWN)));
        for payload in [
            &[][..],
            &[0; 8],
            &[8, 0, 0, 0, 0, 0, 0, 0, 0],
            &[0, 1, 0, 0, 0, 0, 0, 0, 0],
        ] {
            assert!(matches!(
                request(&frame(KIND_ANALYZE, payload)),
                FrameError::Malformed(_)
            ));
        }
        assert!(matches!(
            request(&frame(KIND_SHUTDOWN, &[0])),
            FrameError::Malformed(_)
        ));
        for payload in [&[][..], &[2, b'x'], &[1, 0xff]] {
            assert!(matches!(
                response(&frame(KIND_ERR, payload)),
                FrameError::Malformed(_)
            ));
        }
    }

    #[test]
    fn an_oversized_request_is_not_written() {
        let request = Request::Analyze(Analyze {
            root: PathBuf::from("/".repeat(MAX_REQUEST_BYTES as usize)),
            format: Format::Json,
            coverage: false,
            threads: None,
        });
        let mut bytes = Vec::new();
        assert!(matches!(
            write_request(&mut bytes, &request).unwrap_err(),
            FrameError::TooLarge { .. }
        ));
        assert!(bytes.is_empty());
    }
}
