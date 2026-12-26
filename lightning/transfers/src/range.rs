//! Continue immutable host drops in place. The framing parser and open output
//! file survive transport errors. Local disk and validation errors never retry.
use super::{wire, Client};
use std::{
    io::{self, Read, Write},
    net::TcpStream,
    path::Path,
    time::Duration,
};

pub(super) struct TreeReader<'a> {
    client: &'a Client,
    id: &'a str,
    stream: TcpStream,
    total: Option<u64>,
    position: u64,
    reconnects: u8,
}

impl<'a> TreeReader<'a> {
    fn request(socket: &mut TcpStream, id: &str, position: u64) -> io::Result<u64> {
        wire::text_write(socket, id)?;
        wire::u64_write(socket, position)?;
        wire::check_status(socket)?;
        let size = wire::u64_read(socket)?;
        if size > wire::MAX_FILE_BYTES {
            return Err(wire::fail("Transfer size exceeds limit"));
        }
        Ok(size)
    }

    pub fn open(client: &'a Client, id: &'a str) -> io::Result<Option<Self>> {
        let mut stream = client.connect(wire::GET_TREE_RANGE)?;
        let mut status = [0];
        stream.read_exact(&mut status)?;
        let total = match status[0] {
            wire::SUCCESS => Some(Self::request(&mut stream, id, 0)?),
            wire::FAILURE => {
                stream = client.connect(wire::GET_TREE)?;
                wire::text_write(&mut stream, id)?;
                if wire::check_status(&mut stream).is_err() {
                    return Ok(None);
                }
                None
            }
            _ => return Err(wire::fail("Invalid tree response")),
        };
        Ok(Some(Self {
            client,
            id,
            stream,
            total,
            position: 0,
            reconnects: 0,
        }))
    }

    pub fn extract(&mut self, staging: &Path) -> io::Result<()> {
        let total = self.total;
        let mut reader = io::BufReader::with_capacity(wire::COPY_BUFFER_BYTES, self);
        wire::read_sized_tree(
            &mut reader,
            staging,
            wire::MAX_CLIPBOARD_FILES,
            total.unwrap_or(wire::MAX_FILE_BYTES),
            total,
            |_| Ok(()),
        )?;
        Ok(())
    }

    pub fn finish(&mut self, ok: bool) {
        if self.total.is_some() {
            let _ = self
                .stream
                .write_all(&[if ok { wire::SUCCESS } else { wire::FAILURE }]);
        }
    }

    fn reconnect(&mut self) -> io::Result<()> {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        loop {
            self.reconnects += 1;
            std::thread::sleep(Duration::from_millis(150 * u64::from(self.reconnects)));
            let result = (|| {
                let mut socket = self.client.connect(wire::GET_TREE_RANGE)?;
                wire::check_status(&mut socket)?;
                let size = Self::request(&mut socket, self.id, self.position)?;
                if Some(size) != self.total {
                    return Err(wire::fail("Queued transfer changed"));
                }
                self.stream = socket;
                Ok(())
            })();
            match result {
                Err(e) if self.reconnects < 4 && transient(&e) => continue,
                other => return other,
            }
        }
    }
}

fn transient(err: &io::Error) -> bool {
    use io::ErrorKind::*;
    matches!(
        err.kind(),
        ConnectionAborted
            | ConnectionReset
            | UnexpectedEof
            | TimedOut
            | BrokenPipe
            | WouldBlock
            | ConnectionRefused
            | NotConnected
    )
}

impl Read for TreeReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            let error = match self.stream.read(buf) {
                Ok(0) => io::ErrorKind::UnexpectedEof.into(),
                Ok(n) => {
                    self.position += n as u64;
                    self.reconnects = 0;
                    return Ok(n);
                }
                Err(error) => error,
            };
            if self.total.is_none() || self.reconnects >= 4 || !transient(&error) {
                return Err(error);
            }
            self.reconnect()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "paired with the manager's windows_folder_resume test"]
    fn resume_fixture() {
        let client =
            super::super::configured_client(Path::new("fixture.conf"), "guest".into()).unwrap();
        let id = std::fs::read_to_string("fixture.id").unwrap();
        let mut reader = TreeReader::open(&client, &id).unwrap().unwrap();
        assert_eq!(reader.total, Some(3720 * 1024 * 1024));
        reader.extract(Path::new("guest")).unwrap();
        reader.finish(true);
    }
}
