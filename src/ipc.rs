//! One request per connection. Wire version 1 is part of the socket name.
//! Neither scripts, file paths nor executable commands are accepted here.
use crate::run::{Frame, Mode, Preview, Window};
use crate::{
    anchor_image::AnchorImage,
    permissions::{Access, Missing},
};
use anyhow::{Context, Result, ensure};
use cua_driver_contract::AppInfo;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{ffi::OsStringExt, fs::MetadataExt, io::AsRawFd, net::UnixStream},
    path::{Path, PathBuf},
};

pub const SOCKET: &str = "desktop-v1.sock";
pub const MAX_REQUEST: usize = 256 * 1024;
pub const MAX_REPLY: usize = 48 * 1024 * 1024;

pub fn directory() -> Result<PathBuf> {
    Ok(dirs::home_dir()
        .context("找不到使用者目錄")?
        .join(".rustomation"))
}

pub fn service_app() -> Result<PathBuf> {
    Ok(dirs::home_dir()
        .context("找不到使用者目錄")?
        .join("Applications/Rustomation Service.app"))
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status,
    Stop,
    Shutdown,
    Permissions {
        request: bool,
    },
    Apps,
    Windows,
    Locate {
        window: Window,
        label: String,
        mode: Mode,
        image: bool,
    },
    LocateImage {
        window: Window,
        reference: AnchorImage,
        mode: Mode,
        image: bool,
    },
    Run {
        plan: Box<Preview>,
        detach: bool,
    },
    // An older service must reject an image plan instead of ignoring its PNG.
    RunImage {
        plan: Box<Preview>,
        detach: bool,
    },
}

#[derive(Default, Clone, Serialize, Deserialize, Debug)]
pub struct Status {
    pub running: bool,
    pub completed: usize,
    pub total: usize,
    pub message: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum Reply {
    Status(Status),
    Permissions(Access),
    Apps(Vec<AppInfo>),
    Windows(Vec<Window>),
    Frame(Frame),
    Message(String),
    Clicked(usize),
    KeySent(usize),
    ActionSent(usize),
    Done,
    Missing { required: Access, granted: Access },
    Error(String),
}

impl Reply {
    pub fn error(err: &anyhow::Error) -> Self {
        match err.downcast_ref::<Missing>() {
            Some(m) => Self::Missing {
                required: m.required,
                granted: m.granted,
            },
            None => Self::Error(format!("{err:#}")),
        }
    }

    pub fn checked(self) -> Result<Self> {
        match self {
            Self::Missing { required, granted } => Err(Missing { required, granted }.into()),
            Self::Error(message) => anyhow::bail!("{message}"),
            other => Ok(other),
        }
    }
}

pub fn send(writer: &mut impl Write, payload: &impl Serialize, limit: usize) -> Result<()> {
    let bytes = serde_json::to_vec(payload)?;
    ensure!(bytes.len() <= limit, "服務訊息過大");
    writer.write_all(&u32::try_from(bytes.len())?.to_be_bytes())?;
    writer.write_all(&bytes)?;
    Ok(())
}

pub fn receive<T: DeserializeOwned>(reader: &mut impl Read, limit: usize) -> Result<T> {
    let mut header = [0; 4];
    reader.read_exact(&mut header)?;
    let len = u32::from_be_bytes(header) as usize;
    ensure!((1..=limit).contains(&len), "無效的服務訊息長度");
    let mut body = vec![0; len];
    reader.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body)?)
}

pub fn check_directory(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    // SAFETY: geteuid has no preconditions.
    ensure!(
        meta.is_dir() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0,
        "服務目錄必須為使用者本人擁有的私有目錄 (0700)"
    );
    Ok(())
}

/// Use kernel-provided peer identity, never values from the request.
/// Path approval supports local ad-hoc builds. It is not a signing identity.
pub fn peer_path(socket: &UnixStream) -> Result<PathBuf> {
    let fd = socket.as_raw_fd();
    let (mut uid, mut gid, mut pid) = (0, 0, 0i32);
    let mut size = size_of::<libc::pid_t>() as libc::socklen_t;
    let mut path = vec![0u8; 4096];
    // SAFETY: fd stays open, all out-parameters point to initialized storage
    // of the documented sizes, and proc_pidpath receives the buffer capacity.
    unsafe {
        if libc::getpeereid(fd, &mut uid, &mut gid) != 0 {
            return Err(io::Error::last_os_error().into());
        }
        ensure!(uid == libc::geteuid(), "服務只允許相同使用者");
        if libc::getsockopt(
            fd,
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&raw mut pid).cast(),
            &mut size,
        ) != 0
        {
            return Err(io::Error::last_os_error().into());
        }
        ensure!(
            pid > 0 && size as usize == size_of::<libc::pid_t>(),
            "無法驗證程序"
        );
        let len = libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32);
        if len <= 0 {
            return Err(io::Error::last_os_error().into());
        }
        path.truncate(len as usize);
    }
    Ok(PathBuf::from(std::ffi::OsString::from_vec(path)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_frames_do_not_consume_the_next_message() {
        let mut bytes = vec![];
        send(&mut bytes, &Request::Windows, MAX_REQUEST).unwrap();
        send(&mut bytes, &Request::Status, MAX_REQUEST).unwrap();
        let mut bytes = bytes.as_slice();
        assert!(matches!(
            receive(&mut bytes, MAX_REQUEST).unwrap(),
            Request::Windows
        ));
        assert!(matches!(
            receive(&mut bytes, MAX_REQUEST).unwrap(),
            Request::Status
        ));
        for header in [0, 1, MAX_REQUEST as u32 + 1, u32::MAX] {
            assert!(receive::<Request>(&mut header.to_be_bytes().as_slice(), MAX_REQUEST).is_err());
        }
        assert!(send(&mut vec![], &Request::Status, 1).is_err());
    }
    #[test]
    fn errors_retain_permission_information() {
        let err = Access::WINDOWS.check(Access::default()).unwrap_err();
        assert!(matches!(Reply::error(&err).checked(), Err(e) if e.is::<Missing>()));
    }
}
