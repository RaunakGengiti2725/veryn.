//! The client half: one connection, one request, one response.

use std::{io, os::unix::net::UnixStream, path::Path, time::Duration};

use crate::protocol::{self, FrameError, Request, Response};

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("could not make the root absolute: {0}")]
    Root(#[source] io::Error),
    #[error("could not connect to the daemon: {0}")]
    Connect(#[source] io::Error),
    #[error(transparent)]
    Frame(#[from] FrameError),
}

/// Sends `request` to the daemon at `socket_path` and returns its answer.
///
/// `timeout` bounds each wait on the socket, so it must exceed the longest analysis the
/// caller is willing to wait for. A relative analysis root is resolved against this
/// process's working directory first, because the daemon's is unrelated.
pub fn request(
    socket_path: &Path,
    request: &Request,
    timeout: Duration,
) -> Result<Response, ClientError> {
    let mut request = request.clone();
    if let Request::Analyze(analyze) = &mut request {
        analyze.root = std::path::absolute(&analyze.root).map_err(ClientError::Root)?;
    }
    let mut stream = UnixStream::connect(socket_path).map_err(ClientError::Connect)?;
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(timeout)))
        .map_err(ClientError::Connect)?;
    protocol::write_request(&mut stream, &request)?;
    Ok(protocol::read_response(&mut stream)?)
}
