//! The client half: one connection, one request, one response.

use std::{io, os::unix::net::UnixStream, path::Path, time::Duration};

use crate::protocol::{self, FrameError, Request, Response};

/// Why [`request`] returned no [`Response`]. A response that is itself an error (a
/// failed analysis, a busy daemon) is not one of these.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// A relative root could not be resolved, because the working directory is gone.
    #[error("could not make the root absolute: {0}")]
    Root(#[source] io::Error),
    /// Nothing is listening at the socket path, or it could not be reached.
    #[error("could not connect to the daemon: {0}")]
    Connect(#[source] io::Error),
    /// The exchange failed after connecting: the request does not fit a frame, the
    /// daemon hung up or timed out, or its answer does not decode.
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
    // An empty root is no path at all. It goes as it is, and the daemon refuses it
    // as the CLI refuses an empty argument: a usage error.
    if let Request::Analyze(analyze) = &mut request
        && !analyze.root.as_os_str().is_empty()
    {
        analyze.root = std::path::absolute(&analyze.root).map_err(ClientError::Root)?;
    }
    let stream = UnixStream::connect(socket_path).map_err(ClientError::Connect)?;
    exchange(stream, &request, timeout)
}

fn exchange(
    mut stream: UnixStream,
    request: &Request,
    timeout: Duration,
) -> Result<Response, ClientError> {
    if timeout.is_zero() {
        let error = io::Error::new(io::ErrorKind::InvalidInput, "timeout must be non-zero");
        return Err(FrameError::Io(error).into());
    }
    let sent = stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(timeout)))
        .map_err(FrameError::Io)
        .and_then(|()| protocol::write_request(&mut stream, request));
    match sent {
        Ok(()) => Ok(protocol::read_response(&mut stream)?),
        // A daemon that turns the connection away ("daemon is busy") answers and hangs
        // up without reading. If that lands first, sending fails (a broken pipe, or on
        // macOS a refused socket option) while the answer is already waiting to be
        // read. Prefer it to the bare i/o error. The read cannot hang: the timeout was
        // set, or setting it failed because the peer is gone.
        Err(FrameError::Io(error)) => {
            protocol::read_response(&mut stream).map_err(|_| FrameError::Io(error).into())
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ErrorKind;

    /// `exchange` on its own thread, so that one that never returns fails this test
    /// instead of hanging the run.
    fn bounded(stream: UnixStream, timeout: Duration) -> Result<Response, ClientError> {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(exchange(stream, &Request::Shutdown, timeout));
        });
        receiver
            .recv_timeout(Duration::from_secs(20))
            .expect("the exchange did not return")
    }

    #[test]
    fn an_answer_sent_before_the_request_is_still_returned() {
        let busy = Response::Err {
            kind: ErrorKind::Runtime,
            message: "daemon is busy".to_owned(),
        };
        let (client, mut daemon) = UnixStream::pair().unwrap();
        protocol::write_response(&mut daemon, &busy).unwrap();
        drop(daemon);
        let timeout = Duration::from_secs(5);
        assert_eq!(bounded(client, timeout).unwrap(), busy);

        // With nothing waiting, the failure to send is what the caller sees.
        let (client, daemon) = UnixStream::pair().unwrap();
        drop(daemon);
        assert!(matches!(
            bounded(client, timeout),
            Err(ClientError::Frame(FrameError::Io(_)))
        ));
        let (client, _daemon) = UnixStream::pair().unwrap();
        assert!(matches!(
            bounded(client, Duration::ZERO),
            Err(ClientError::Frame(FrameError::Io(_)))
        ));
    }
}
