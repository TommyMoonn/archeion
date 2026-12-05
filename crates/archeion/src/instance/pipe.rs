use std::{
    ffi::c_void,
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_BROKEN_PIPE, ERROR_INSUFFICIENT_BUFFER, ERROR_IO_PENDING, ERROR_NO_DATA,
        ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, HANDLE,
        INVALID_HANDLE_VALUE, LocalFree, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_GROUPS, TOKEN_QUERY, TokenLogonSid,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_READ_ATTRIBUTES,
        FILE_READ_DATA, FILE_WRITE_DATA, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile,
        SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
            PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, WaitNamedPipeW,
        },
        Threading::{
            CreateEventW, GetCurrentProcess, INFINITE, OpenProcess, OpenProcessToken,
            PROCESS_QUERY_LIMITED_INFORMATION, SetEvent, WaitForMultipleObjects,
            WaitForSingleObject,
        },
    },
};

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Callers pass newly created, valid owned Windows handles.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: Windows allocated this pointer with the LocalAlloc family.
        unsafe { LocalFree(self.0) };
    }
}

fn logon_sid(process: HANDLE) -> io::Result<String> {
    let mut token = null_mut();
    let mut bytes = 0;
    // SAFETY: The process is live, and both calls receive writable outputs.
    let result = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = owned(token)?;
    // SAFETY: A null buffer requests the length of the logon SID information.
    let needed = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenLogonSid,
            null_mut(),
            0,
            &mut bytes,
        )
    };
    if needed != 0
        || io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
        || (bytes as usize) < size_of::<TOKEN_GROUPS>()
    {
        return Err(io::Error::other("Windows logon identity is unavailable"));
    }
    let mut buffer = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
    // SAFETY: The initialized buffer has pointer alignment and the required
    // length. On success Windows initializes TOKEN_GROUPS and its SID.
    let result = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenLogonSid,
            buffer.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The successful query initialized this aligned TOKEN_GROUPS.
    let groups = unsafe { &*buffer.as_ptr().cast::<TOKEN_GROUPS>() };
    if groups.GroupCount != 1 || groups.Groups[0].Sid.is_null() {
        return Err(io::Error::other("Windows token has no unique logon SID"));
    }
    let mut sid = null_mut();
    // SAFETY: The groups buffer retains the SID for this call.
    if unsafe { ConvertSidToStringSidW(groups.Groups[0].Sid, &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _allocation = LocalAllocation(sid.cast());
    // SAFETY: The successful conversion returned a NUL-terminated wide string.
    let units = unsafe {
        std::slice::from_raw_parts(
            sid,
            windows_sys::Win32::Globalization::lstrlenW(sid) as usize,
        )
    };
    String::from_utf16(units).map_err(io::Error::other)
}

pub(super) struct PipeAddress {
    name: Vec<u16>,
    logon_sid: String,
}

impl PipeAddress {
    pub(super) fn new(identity: &str) -> io::Result<Self> {
        // SAFETY: The current-process pseudo handle is valid in this process.
        let logon_sid = logon_sid(unsafe { GetCurrentProcess() })?;
        Ok(Self {
            name: wide(&format!(r"\\.\pipe\{identity}.{logon_sid}.activation")),
            logon_sid,
        })
    }
}

pub(super) struct Signal(OwnedHandle);

impl Signal {
    pub(super) fn new() -> io::Result<Self> {
        // SAFETY: Null name and attributes request a private, unnamed event.
        owned(unsafe { CreateEventW(null(), 1, 0, null()) }).map(Self)
    }

    pub(super) fn duplicate(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    pub(super) fn set(&self) {
        // SAFETY: This owned handle remains a live event.
        unsafe { SetEvent(self.0.as_raw_handle()) };
    }

    pub(super) fn is_set(&self) -> bool {
        // SAFETY: This owned handle remains a live event.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }

    pub(super) fn wait_or_stop(&self, stop: &Self, timeout: Duration) -> bool {
        let events = [self.0.as_raw_handle(), stop.0.as_raw_handle()];
        // SAFETY: Both event handles remain live for this bounded wait.
        unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, millis(timeout)) == WAIT_OBJECT_0 }
    }
}

pub(super) struct Pipe(OwnedHandle);

impl Pipe {
    pub(super) fn listen(address: &PipeAddress) -> io::Result<Self> {
        let acl = wide(&format!("D:P(A;;GA;;;{})", address.logon_sid));
        let mut descriptor = null_mut();
        // SAFETY: The input is a NUL-terminated SDDL string and the output
        // receives an allocation released with LocalFree.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                acl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let _allocation = LocalAllocation(descriptor.cast());
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.cast(),
            bInheritHandle: 0,
        };
        // SAFETY: The DACL, security attributes, and pipe name live through
        // the call. One first-instance handle owns election and listening.
        owned(unsafe {
            CreateNamedPipeW(
                address.name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                512,
                super::MAX_REQUEST_BYTES as u32,
                1000,
                &security,
            )
        })
        .map(Self)
    }

    pub(super) fn duplicate(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    pub(super) fn connect(address: &PipeAddress, timeout: Duration) -> io::Result<Self> {
        let deadline = Instant::now() + timeout;
        let pipe = loop {
            // SAFETY: The name is a live NUL-terminated local pipe path.
            let result = owned(unsafe {
                CreateFileW(
                    address.name.as_ptr(),
                    FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES,
                    0,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    null_mut(),
                )
            });
            match result {
                Ok(handle) => break Self(handle),
                Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                    let wait = deadline.saturating_duration_since(Instant::now());
                    if wait.is_zero() {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "Activation pipe is busy",
                        ));
                    }
                    // SAFETY: The pipe name remains live through the wait.
                    if unsafe { WaitNamedPipeW(address.name.as_ptr(), millis(wait).max(1)) } == 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Err(error) => return Err(error),
            }
        };
        let mut pid = 0;
        // SAFETY: The handle is a connected pipe and pid is writable.
        if unsafe { GetNamedPipeServerProcessId(pipe.0.as_raw_handle(), &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: The query opens an independently owned process handle.
        let server = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
        if logon_sid(server.as_raw_handle())? != address.logon_sid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Activation peer belongs to another logon",
            ));
        }
        Ok(pipe)
    }

    pub(super) fn accept(&self, stop: &Signal) -> io::Result<()> {
        loop {
            let result = self.io(None, Some(stop), |handle, operation| {
                // SAFETY: The live operation remains in scope until completion.
                if unsafe { ConnectNamedPipe(handle, operation) } != 0 {
                    return Ok(true);
                }
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) {
                    return Ok(false);
                }
                Err(error)
            });
            match result {
                Ok(_) => return Ok(()),
                Err(error)
                    if matches!(
                        error.raw_os_error().map(|code| code as u32),
                        Some(ERROR_NO_DATA | ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED)
                    ) =>
                {
                    self.disconnect()
                }
                Err(error) => return Err(error),
            }
        }
    }

    pub(super) fn disconnect(&self) {
        // SAFETY: This call is made by the server after all I/O settles.
        unsafe { DisconnectNamedPipe(self.0.as_raw_handle()) };
    }

    pub(super) fn read(
        &self,
        buffer: &mut [u8],
        timeout: Duration,
        stop: Option<&Signal>,
    ) -> io::Result<usize> {
        let count = self.io(Some(timeout), stop, |handle, operation| {
            // SAFETY: The buffer and OVERLAPPED remain live through completion.
            bool_result(unsafe {
                ReadFile(
                    handle,
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                    null_mut(),
                    operation,
                )
            })
            .map(|()| true)
        })?;
        Ok(count as usize)
    }

    pub(super) fn write(
        &self,
        bytes: &[u8],
        timeout: Duration,
        stop: Option<&Signal>,
    ) -> io::Result<()> {
        let count = self.io(Some(timeout), stop, |handle, operation| {
            // SAFETY: The buffer and OVERLAPPED remain live through completion.
            bool_result(unsafe {
                WriteFile(
                    handle,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    null_mut(),
                    operation,
                )
            })
            .map(|()| true)
        })?;
        if count as usize != bytes.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "Activation pipe closed",
            ));
        }
        Ok(())
    }

    fn io(
        &self,
        timeout: Option<Duration>,
        stop: Option<&Signal>,
        start: impl FnOnce(HANDLE, &mut OVERLAPPED) -> io::Result<bool>,
    ) -> io::Result<u32> {
        let event = Signal::new()?;
        let handle = self.0.as_raw_handle();
        let mut operation = OVERLAPPED {
            hEvent: event.0.as_raw_handle(),
            ..Default::default()
        };
        let waits = [
            operation.hEvent,
            stop.map_or(null_mut(), |signal| signal.0.as_raw_handle()),
        ];
        let mut count = 0;
        let pending = match start(handle, &mut operation) {
            Ok(false) => return Ok(0), // The client was already connected.
            Ok(true) => false,
            Err(error) if error.raw_os_error() == Some(ERROR_IO_PENDING as i32) => true,
            Err(error) => return Err(error),
        };
        if pending {
            // SAFETY: The wait list holds the live completion event and,
            // when provided, the live shutdown event.
            let status = unsafe {
                WaitForMultipleObjects(
                    1 + u32::from(stop.is_some()),
                    waits.as_ptr(),
                    0,
                    timeout.map_or(INFINITE, millis),
                )
            };
            if status != WAIT_OBJECT_0 {
                let failure = match status {
                    WAIT_TIMEOUT => {
                        io::Error::new(io::ErrorKind::TimedOut, "Activation pipe timed out")
                    }
                    WAIT_FAILED => io::Error::last_os_error(),
                    _ => io::Error::new(io::ErrorKind::Interrupted, "Activation listener stopped"),
                };
                // SAFETY: Cancellation may race with completion. Wait for
                // the driver to release the OVERLAPPED and I/O buffer.
                unsafe {
                    CancelIoEx(handle, &operation);
                    GetOverlappedResult(handle, &operation, &mut count, 1);
                }
                return Err(failure);
            }
        }
        // SAFETY: I/O completed synchronously or signaled the completion event.
        bool_result(unsafe { GetOverlappedResult(handle, &operation, &mut count, 0) })?;
        Ok(count)
    }
}

fn bool_result(result: i32) -> io::Result<()> {
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn millis(duration: Duration) -> u32 {
    duration.as_millis().min(u128::from(INFINITE - 1)) as u32
}
