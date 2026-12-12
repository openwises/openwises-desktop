//! The Unix sync replica's pinned directory capability. Every descendant open
//! is relative to an already-open parent and rejects symbolic links.
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::{Component, Path};
use std::sync::Arc;

#[derive(Clone)]
pub struct Dir(Arc<File>);

fn name(value: &str) -> io::Result<CString> {
    if value.is_empty() || value == "." || value == ".." || value.contains(['/', '\\', '\0']) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid component"));
    }
    CString::new(value).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid component"))
}

fn owned(fd: libc::c_int) -> io::Result<File> {
    if fd < 0 { return Err(io::Error::last_os_error()); }
    // SAFETY: a successful open/dup returns a new descriptor owned here.
    Ok(unsafe { File::from_raw_fd(fd) })
}

impl Dir {
    pub fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "root must be absolute")); }
        let root = CString::new("/").unwrap();
        // SAFETY: the constant root string is NUL-terminated; fd is newly owned.
        let mut current = Dir(Arc::new(owned(unsafe { libc::open(root.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) })?));
        for part in path.components() {
            match part {
                Component::RootDir => {},
                Component::Normal(value) => { current = current.child(value.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "non-UTF8 component"))?)?; },
                _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "non-normal root")),
            }
        }
        Ok(current)
    }

    pub fn metadata(&self) -> io::Result<std::fs::Metadata> { self.0.metadata() }

    pub fn child(&self, component: &str) -> io::Result<Self> {
        let n = name(component)?;
        // SAFETY: parent remains alive, name is one validated component, and
        // openat returns a new descriptor which owned() closes on drop.
        let fd = unsafe { libc::openat(self.0.as_raw_fd(), n.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
        Ok(Dir(Arc::new(owned(fd)?)))
    }

    pub fn parent(&self, rel: &str, create: bool) -> io::Result<(Dir, String)> {
        let mut parts: Vec<_> = rel.split('/').collect();
        let leaf = parts.pop().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty path"))?;
        name(leaf)?;
        let mut current = self.clone();
        for component in parts {
            match current.child(component) {
                Ok(next) => current = next,
                Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
                    match current.mkdir(component) { Ok(()) => {}, Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}, Err(e) => return Err(e) }
                    current = current.child(component)?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok((current, leaf.to_string()))
    }

    pub fn lstat(&self, component: &str) -> io::Result<libc::stat> {
        let n = name(component)?;
        let mut value = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: stat writes the initialized platform struct only on success.
        if unsafe { libc::fstatat(self.0.as_raw_fd(), n.as_ptr(), value.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { value.assume_init() })
    }

    pub fn file(&self, component: &str, create: bool) -> io::Result<File> {
        let n = name(component)?;
        let access = if create { libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL } else { libc::O_RDONLY };
        // NONBLOCK prevents a concurrent FIFO replacement from hanging the app;
        // metadata below still requires a plain regular file.
        let fd = unsafe { libc::openat(self.0.as_raw_fd(), n.as_ptr(), access | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK, 0o600) };
        let file = owned(fd)?;
        if !file.metadata()?.is_file() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file")); }
        Ok(file)
    }

    pub fn mkdir(&self, component: &str) -> io::Result<()> {
        let n = name(component)?;
        if unsafe { libc::mkdirat(self.0.as_raw_fd(), n.as_ptr(), 0o755) } != 0 { return Err(io::Error::last_os_error()); }
        Ok(())
    }

    pub fn unlink(&self, component: &str, directory: bool) -> io::Result<()> {
        let n = name(component)?;
        if unsafe { libc::unlinkat(self.0.as_raw_fd(), n.as_ptr(), if directory { libc::AT_REMOVEDIR } else { 0 }) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn rename(&self, source: &str, target_dir: &Dir, target: &str, exclusive: bool) -> io::Result<()> {
        let from = name(source)?; let to = name(target)?;
        let result;
        if exclusive {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            { result = unsafe { libc::renameat2(self.0.as_raw_fd(), from.as_ptr(), target_dir.0.as_raw_fd(), to.as_ptr(), libc::RENAME_NOREPLACE as _) }; }
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            { result = unsafe { libc::renameatx_np(self.0.as_raw_fd(), from.as_ptr(), target_dir.0.as_raw_fd(), to.as_ptr(), libc::RENAME_EXCL) }; }
            #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")))]
            { return Err(io::Error::new(io::ErrorKind::Unsupported, "exclusive rename is unavailable")); }
        } else {
            result = unsafe { libc::renameat(self.0.as_raw_fd(), from.as_ptr(), target_dir.0.as_raw_fd(), to.as_ptr()) };
        }
        if result != 0 { return Err(io::Error::last_os_error()); }
        Ok(())
    }

    pub fn names(&self) -> io::Result<Vec<String>> {
        // A fresh open description (not dup) gives each scan its own directory
        // offset. fdopendir owns it; the original root stays pinned.
        let dot = CString::new(".").unwrap();
        let duplicate = owned(unsafe { libc::openat(self.0.as_raw_fd(), dot.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) })?;
        let raw = duplicate.as_raw_fd();
        let stream = unsafe { libc::fdopendir(raw) };
        if stream.is_null() { return Err(io::Error::last_os_error()); }
        std::mem::forget(duplicate);
        let mut names = Vec::new();
        let mut failure = None;
        loop {
            #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
            unsafe { *libc::__error() = 0; }
            #[cfg(any(target_os = "linux", target_os = "android"))]
            unsafe { *libc::__errno_location() = 0; }
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(0) { failure = Some(e); }
                break;
            }
            let bytes = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if let Ok(value) = std::str::from_utf8(bytes) {
                if value != "." && value != ".." { names.push(value.to_string()); }
            }
        }
        unsafe { libc::closedir(stream); }
        if let Some(e) = failure { return Err(e); }
        names.sort();
        Ok(names)
    }
}

pub fn directory(mode: libc::mode_t) -> bool { mode & libc::S_IFMT == libc::S_IFDIR }
pub fn regular(mode: libc::mode_t) -> bool { mode & libc::S_IFMT == libc::S_IFREG }
