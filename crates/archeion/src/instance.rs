//! Windows single-instance election and activation transport.

mod pipe;

use std::{
    io,
    sync::mpsc::{SyncSender, sync_channel},
    thread::{self, JoinHandle},
    time::Duration,
};

use pipe::{Pipe, PipeAddress, Signal};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const ACTIVATE: u8 = 1;
const ACCEPTED: u8 = 1;
const REJECTED: u8 = 2;

pub(crate) enum Launch {
    Primary(Instance, async_channel::Receiver<Activation>),
    Forwarded,
}

pub(crate) struct Activation(SyncSender<bool>);

impl Activation {
    pub(crate) fn complete(self, accepted: bool) {
        let _ = self.0.send(accepted);
    }
}

pub(crate) struct Instance {
    stop: Signal,
    worker: Option<JoinHandle<()>>,
    _reservation: Pipe,
}

impl Instance {
    pub(crate) fn acquire(identity: &str) -> io::Result<Launch> {
        let address = PipeAddress::new(identity)?;
        let pipe = match Pipe::listen(&address) {
            Ok(pipe) => pipe,
            Err(error)
                if matches!(
                    error.raw_os_error().map(|code| code as u32),
                    Some(ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY)
                ) =>
            {
                let pipe = Pipe::connect(&address, REQUEST_TIMEOUT)?;
                pipe.write(ACTIVATE, REQUEST_TIMEOUT, None)?;
                return match pipe.read(REQUEST_TIMEOUT, None)? {
                    ACCEPTED => Ok(Launch::Forwarded),
                    REJECTED => Err(io::Error::other("The running instance declined activation")),
                    _ => Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "The running instance returned an invalid activation response",
                    )),
                };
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

fn serve(pipe: Pipe, stop: &Signal, queue: &async_channel::Sender<Activation>) {
    while !stop.is_set() {
        if let Err(error) = pipe.accept(stop) {
            if !stop.is_set() {
                eprintln!("Archeion activation listener stopped: {error}");
            }
            break;
        }
        let accepted = match pipe.read(REQUEST_TIMEOUT, Some(stop)) {
            Ok(ACTIVATE) => {
                let (reply, response) = sync_channel(1);
                queue.try_send(Activation(reply)).is_ok()
                    && response.recv_timeout(REQUEST_TIMEOUT) == Ok(true)
            }
            _ => false,
        };
        if pipe
            .write(
                if accepted { ACCEPTED } else { REJECTED },
                REQUEST_TIMEOUT,
                Some(stop),
            )
            .is_ok()
        {
            // A disconnect discards unread reply bytes. Wait for the client
            // to read and close, bounded even if it stops responding.
            let _ = pipe.read(REQUEST_TIMEOUT, Some(stop));
        }
        pipe.disconnect();
    }
}
