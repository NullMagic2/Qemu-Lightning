//! Local QEMU control channels. A stalled QEMU can fill its listener queue
//! before our first read, so install the Linux send timeout before connect.
use rustix::net::{self, AddressFamily, SocketAddrUnix, SocketFlags, SocketType};
use std::{io, os::unix::net::UnixStream, path::Path, time::Duration};

pub(crate) fn connect(path: &Path, timeout: Duration) -> io::Result<UnixStream> {
    let address = SocketAddrUnix::new(path)?;
    let stream = UnixStream::from(net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    )?);
    stream.set_write_timeout(Some(timeout))?;
    net::connect(&stream, &address)?;
    stream.set_read_timeout(Some(timeout))?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_path_before_connecting() {
        let err = connect(Path::new("vm\0qmp"), Duration::from_secs(1)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }
}
