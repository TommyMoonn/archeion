//! Windows single-instance election and activation transport.

mod pipe;

use std::{
    ffi::OsString,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::activation::{Failure, MAX_PATH_UNITS, Request, check_path};
use pipe::{Pipe, PipeAddress, Signal};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const NORMAL: u8 = 1;
const EXTERNAL: u8 = 2;
const ACCEPTED: u8 = 1;
const MAX_REQUEST_BYTES: usize = 1 + MAX_PATH_UNITS * 2;

fn encode(request: &Request) -> Vec<u8> {
    match request {
        Request::Normal => vec![NORMAL],
        Request::External(path) => std::iter::once(EXTERNAL)
            .chain(path.as_os_str().encode_wide().flat_map(u16::to_le_bytes))
            .collect(),
    }
}

fn decode(bytes: &[u8]) -> Result<Request, Failure> {
    match bytes {
        [NORMAL] => Ok(Request::Normal),
        [EXTERNAL, wide @ ..] if !wide.is_empty() && wide.len().is_multiple_of(2) => {
            let units: Vec<_> = wide
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            let path = PathBuf::from(OsString::from_wide(&units));
            check_path(&path)?;
            Ok(Request::External(path))
        }
        _ => Err(Failure::InvalidPath),
    }
}

pub(crate) enum Launch {
    Primary(Instance, async_channel::Receiver<Activation>),
    Forwarded,
}

pub(crate) struct Activation {
    pub(crate) request: Request,
    pub(crate) deadline: Instant,
    reply: Arc<Reply>,
}

impl Activation {
    pub(crate) fn complete(self, result: Result<(), Failure>) {
        if let Ok(mut response) = self.reply.result.lock() {
            *response = result;
        }
    }
}

impl Drop for Activation {
    fn drop(&mut self) {
        self.reply.ready.set();
    }
}

struct Reply {
    ready: Signal,
    result: Mutex<Result<(), Failure>>,
}

pub(crate) struct Instance {
    stop: Signal,
    worker: Option<JoinHandle<()>>,
    _reservation: Pipe,
}

impl Instance {
    pub(crate) fn acquire(identity: &str, request: &Request) -> io::Result<Launch> {
        let address = PipeAddress::new(identity)?;
        let pipe = match Pipe::listen(&address) {
            Ok(pipe) => pipe,
            Err(error)
                if matches!(
                    error.raw_os_error().map(|code| code as u32),
                    Some(ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY)
                ) =>
            {
                return forward(&address, request);
            }
            Err(error) => return Err(error),
        };

        let reservation = pipe.duplicate()?;
        let stop = Signal::new()?;
        let worker_stop = stop.duplicate()?;
        let (queue, requests) = async_channel::bounded(1);
        let worker = thread::Builder::new()
            .name("archeion-activation".into())
            .spawn(move || serve(pipe, &worker_stop, &queue))?;
        Ok(Launch::Primary(
            Self {
                stop,
                worker: Some(worker),
                _reservation: reservation,
            },
            requests,
        ))
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn forward(address: &PipeAddress, request: &Request) -> io::Result<Launch> {
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let remaining = || deadline.saturating_duration_since(Instant::now());
    let pipe = Pipe::connect(address, remaining())?;
    pipe.write(&encode(request), remaining(), None)?;
    let mut response = [0; 2];
    let count = pipe
        .read(&mut response, remaining(), None)
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "Could not confirm activation with the running instance. Try again. ({error})"
                ),
            )
        })?;
    match &response[..count] {
        [ACCEPTED] => Ok(Launch::Forwarded),
        [code] => Err(Failure::from_code(*code).map_or_else(invalid_reply, io::Error::from)),
        _ => Err(invalid_reply()),
    }
}

fn invalid_reply() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "The running instance returned an invalid activation response",
    )
}

fn serve(pipe: Pipe, stop: &Signal, queue: &async_channel::Sender<Activation>) {
    let mut message = vec![0; MAX_REQUEST_BYTES];
    while !stop.is_set() {
        if let Err(error) = pipe.accept(stop) {
            if !stop.is_set() {
                eprintln!("Archeion activation listener stopped: {error}");
            }
            break;
        }
        let result = (|| {
            let count = pipe
                .read(&mut message, REQUEST_TIMEOUT, Some(stop))
                .map_err(|_| Failure::InvalidPath)?;
            let request = decode(&message[..count])?;
            let deadline = Instant::now() + REQUEST_TIMEOUT;
            let reply = Arc::new(Reply {
                ready: Signal::new().map_err(|_| Failure::Unavailable)?,
                result: Mutex::new(Err(Failure::Unavailable)),
            });
            queue
                .try_send(Activation {
                    request,
                    deadline,
                    reply: Arc::clone(&reply),
                })
                .map_err(|_| Failure::Unavailable)?;
            if !reply
                .ready
                .wait_or_stop(stop, deadline.saturating_duration_since(Instant::now()))
            {
                return Err(Failure::Unavailable);
            }
            *reply.result.lock().map_err(|_| Failure::Unavailable)?
        })();
        if pipe
            .write(
                &[result.map_or_else(|failure| failure as u8, |()| ACCEPTED)],
                REQUEST_TIMEOUT,
                Some(stop),
            )
            .is_ok()
        {
            // A disconnect discards unread reply bytes. Wait for the client
            // to read and close, bounded even if it stops responding.
            let _ = pipe.read(&mut message[..1], REQUEST_TIMEOUT, Some(stop));
        }
        pipe.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_and_oversized_frames_and_accepts_the_next_request() {
        let directory = tempfile::tempdir().unwrap();
        let identity = format!(
            "com.archeion.native.test.pipe.{}.{}",
            std::process::id(),
            directory.path().file_name().unwrap().to_string_lossy()
        );
        let Launch::Primary(_instance, requests) =
            Instance::acquire(&identity, &Request::Normal).unwrap()
        else {
            panic!("disposable identity is already in use");
        };
        let address = PipeAddress::new(&identity).unwrap();
        let too_large = vec![EXTERNAL; MAX_REQUEST_BYTES + 1];
        for frame in [&[EXTERNAL, b'A'][..], &[NORMAL, NORMAL][..], &too_large] {
            let client = Pipe::connect(&address, REQUEST_TIMEOUT).unwrap();
            let mut result = [0];
            if client.write(frame, REQUEST_TIMEOUT, None).is_ok()
                && matches!(client.read(&mut result, REQUEST_TIMEOUT, None), Ok(1))
            {
                assert_eq!(result, [Failure::InvalidPath as u8]);
            } else {
                // The server can close an overlong message with unread bytes.
                assert_eq!(frame.len(), too_large.len());
            }
            assert!(requests.is_empty());
        }
        let client = Pipe::connect(&address, REQUEST_TIMEOUT).unwrap();
        client.write(&[NORMAL], REQUEST_TIMEOUT, None).unwrap();
        // Let the host sink consume the request and make an actual routing decision.
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        loop {
            if let Ok(activation) = requests.try_recv() {
                assert!(matches!(activation.request, Request::Normal));
                activation.complete(Ok(()));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "normal request did not reach the host"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut result = [0];
        assert_eq!(client.read(&mut result, REQUEST_TIMEOUT, None).unwrap(), 1);
        assert_eq!(result, [ACCEPTED]);
    }
}
