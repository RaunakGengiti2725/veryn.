//! The client half: one connection, one request, one response.

use std::{io, os::unix::net::UnixStream, path::Path, time::Duration};

use crate::protocol::{self, FrameError, Request, Response};

/// Why [`request`] returned no [`Response`]. A response that is itself an error (a
/// failed analysis, say) is not one of these.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// A relative root could not be resolved, because the working directory is gone.
    #[error("could not make the root absolute: {0}")]
    Root(#[source] io::Error),
    /// Nothing is listening at the socket path, or it could not be reached.
    #[error("could not connect to the daemon: {0}")]
    Connect(#[source] io::Error),
    /// The exchange failed after connecting: the request does not fit a frame, the
    /// daemon hung up (its queue was full, say) or timed out, or its answer does not
    /// decode.
    #[error(transparent)]
    Frame(#[from] FrameError),
}

/// Sends `request` to the daemon at `socket_path` and returns its answer.
///
/// `timeout` bounds each wait on the socket, so it must exceed the longest analysis the
/// caller is willing to wait for. A relative analysis root is resolved against this
/// process's working directory first, because the daemon's is unrelated; an empty
/// one is sent as it is and comes back as a usage error.
pub fn request(
    socket_path: &Path,
    request: &Request,
    timeout: Duration,
) -> Result<Response, ClientError> {
    let mut request = request.clone();
    // An empty root goes as it is: the daemon refuses it as the CLI does, as usage.
    if let Request::Analyze(analyze) = &mut request
        && !analyze.root.as_os_str().is_empty()
    {
        analyze.root = std::path::absolute(&analyze.root).map_err(ClientError::Root)?;
    }
    let mut stream = UnixStream::connect(socket_path).map_err(ClientError::Connect)?;
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(timeout)))
        .map_err(FrameError::Io)?;
    protocol::write_request(&mut stream, &request)?;
    Ok(protocol::read_response(&mut stream)?)
}
