//! Each instance has a unique, local-only, owner-accessible byte pipe.
use std::{io, mem, ptr};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::SECURITY_IDENTIFICATION,
};

fn name(id: &str) -> String {
    format!(r"\\.\pipe\astrae.editor.v1.{id}")
}

fn open(id: &str, first: bool) -> io::Result<NamedPipeServer> {
    // Protected DACL with one allow entry for the owner of the pipe.
    let text: Vec<_> = "D:P(A;;GA;;;OW)\0".encode_utf16().collect();
    let mut descriptor = ptr::null_mut();
    // SAFETY: text is NUL-terminated. Windows returns a LocalAlloc buffer on
    // success, borrowed for CreateNamedPipeW and released immediately afterwards.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let result = ServerOptions::new()
            .reject_remote_clients(true)
            .first_pipe_instance(first)
            .create_with_security_attributes_raw(name(id), ptr::from_mut(&mut attrs).cast());
        LocalFree(descriptor);
        result
    }
}

pub struct Listener {
    id: String,
    pending: NamedPipeServer,
}
impl Listener {
    pub fn bind(id: &str) -> io::Result<Self> {
        Ok(Self {
            id: id.into(),
            pending: open(id, true)?,
        })
    }
    pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
        self.pending.connect().await?;
        Ok(mem::replace(&mut self.pending, open(&self.id, false)?))
    }
}
pub async fn connect(id: &str) -> io::Result<NamedPipeClient> {
    loop {
        match ClientOptions::new()
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name(id))
        {
            Err(e) if e.raw_os_error() == Some(231) => {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await
            }
            other => return other,
        }
    }
}
