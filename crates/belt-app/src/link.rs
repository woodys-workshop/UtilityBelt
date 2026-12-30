//! The link sends a request to the game and returns the reply.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::net::{Ipv4Addr, Shutdown, TcpStream};
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use belt_protocol::{Identity, Mode, Reply, Request, Status, VERSION, read_message, write_message};

/// The window waits for a connection attempt, and on Windows a refused one can take seconds.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(200);
/// How the reason of a failed connection begins while nothing listens on the port.
pub const NO_LISTENER: &str = "cannot connect to";
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

pub trait Link {
    /// An error means the link is broken. A request the game refuses returns `Reply::Error`.
    fn request(&mut self, request: &Request) -> io::Result<Reply>;
}

/// Where the game is: an agent's port on 127.0.0.1, or a memory dump file.
pub enum Source {
    Agent(u16),
    Dump(PathBuf),
}

impl Source {
    /// Opens the link and greets the game.
    pub fn connect(&self) -> Result<(Box<dyn Link>, Identity), Box<dyn Error>> {
        let mut link: Box<dyn Link> = match self {
            Source::Agent(port) => Box::new(
                TcpLink::connect(*port)
                    .map_err(|error| format!("{NO_LISTENER} 127.0.0.1:{port}: {error}"))?,
            ),
            Source::Dump(path) => Box::new(
                File::open(path)
                    .and_then(|mut file| DumpLink::load(&mut file))
                    .map_err(|error| format!("cannot open {}: {error}", path.display()))?,
            ),
        };
        match link.request(&Request::Hello { version: VERSION })? {
            Reply::Identity(identity) => Ok((link, identity)),
            reply => Err(failure(reply)),
        }
    }
}

/// The error for a reply of the wrong kind.
pub fn failure(reply: Reply) -> Box<dyn Error> {
    match reply {
        Reply::Error(message) => message.into(),
        reply => format!("unexpected reply: {reply:?}").into(),
    }
}

/// Reads one range. An error means that the link is broken, and the inner error is why the
/// game has no bytes of the range.
pub fn read(
    link: &mut dyn Link,
    address: u32,
    length: u32,
) -> io::Result<Result<(Status, Vec<u8>), String>> {
    let ranges = vec![(address, length)];
    Ok(match link.request(&Request::Read { ranges })? {
        Reply::Data { status, ranges } => match ranges.into_iter().next().flatten() {
            Some(bytes) => Ok((status, bytes)),
            None => Err(unreadable((address, length))),
        },
        reply => Err(failure(reply).to_string()),
    })
}

/// Why a read has no bytes of a range, which is an address and a length.
pub fn unreadable((address, length): (u32, u32)) -> String {
    format!("cannot read {length} bytes at {address:#010X}")
}

/// Writes a memory dump of the game to a file: the game's identity and the image of its
/// executable. `fetch` reads other memory through the link that it is given. If it returns
/// true, what these reads have of memory outside the image follows the image, each read as
/// its request and the reply to it.
pub fn dump(
    link: &mut dyn Link,
    identity: &Identity,
    path: &str,
    fetch: impl FnOnce(&mut dyn Link) -> bool,
) -> Result<(), Box<dyn Error>> {
    let (base, size) = (identity.image_base, identity.image_size);
    let mut recorder = Recorder {
        link,
        image: base..base.saturating_add(size),
        reads: Vec::new(),
    };
    let reads = if fetch(&mut recorder) {
        recorder.reads
    } else {
        Vec::new()
    };
    let (status, image) = read(link, base, size)??;
    let ranges = vec![Some(image)];
    let mut file = File::create(path).map_err(|error| format!("cannot create {path}: {error}"))?;
    write_message(&mut file, &Reply::Identity(identity.clone()))?;
    write_message(&mut file, &Reply::Data { status, ranges })?;
    for (request, reply) in reads {
        write_message(&mut file, &request)?;
        write_message(&mut file, &reply)?;
    }
    Ok(())
}

/// A link that keeps the reads that go through it, without the ranges that start in the
/// image of the executable: a memory dump has those in its image.
struct Recorder<'a> {
    link: &'a mut dyn Link,
    image: Range<u32>,
    reads: Vec<(Request, Reply)>,
}

impl Link for Recorder<'_> {
    fn request(&mut self, request: &Request) -> io::Result<Reply> {
        let reply = self.link.request(request)?;
        if let (
            Request::Read { ranges },
            Reply::Data {
                status,
                ranges: read,
            },
        ) = (request, &reply)
        {
            let outside = ranges.iter().zip(read);
            let outside = outside.filter(|((address, _), _)| !self.image.contains(address));
            let (ranges, read) = outside
                .map(|(range, bytes)| (*range, bytes.clone()))
                .unzip();
            let reply = Reply::Data {
                status: *status,
                ranges: read,
            };
            self.reads.push((Request::Read { ranges }, reply));
        }
        Ok(reply)
    }
}

struct TcpLink(TcpStream);

impl TcpLink {
    fn connect(port: u16) -> io::Result<Self> {
        let address = (Ipv4Addr::LOCALHOST, port).into();
        let stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(REPLY_TIMEOUT))?;
        Ok(Self(stream))
    }
}

impl Link for TcpLink {
    fn request(&mut self, request: &Request) -> io::Result<Reply> {
        write_message(&mut self.0, request)?;
        read_message(&mut self.0).map_err(|error| {
            // A reply that came later would be read as the reply to the next request.
            let _ = self.0.shutdown(Shutdown::Both);
            match error.kind() {
                // A read timeout is `WouldBlock` on Unix and `TimedOut` on Windows.
                ErrorKind::WouldBlock | ErrorKind::TimedOut => io::Error::new(
                    ErrorKind::TimedOut,
                    format!("no reply within {REPLY_TIMEOUT:?}: another client may be connected"),
                ),
                ErrorKind::UnexpectedEof => {
                    io::Error::new(error.kind(), "the agent closed the connection")
                }
                _ => error,
            }
        })
    }
}

/// A memory dump: the `Identity` reply of the dumped game, a `Data` reply whose one range is
/// the executable image from its base, and then reads of other memory, each as the `Read`
/// request and the `Data` reply to it.
struct DumpLink {
    identity: Identity,
    status: Status,
    /// By address, the bytes of each range that the dump holds.
    ranges: BTreeMap<u32, Vec<u8>>,
}

impl DumpLink {
    fn load(file: &mut impl Read) -> io::Result<Self> {
        let invalid = || io::Error::new(ErrorKind::InvalidData, "not a memory dump");
        let mut dump = Vec::new();
        file.read_to_end(&mut dump)?;
        let mut rest = dump.as_slice();
        let (Reply::Identity(identity), Reply::Data { status, ranges }) =
            (read_message(&mut rest)?, read_message(&mut rest)?)
        else {
            return Err(invalid());
        };
        let image = ranges.into_iter().next().flatten().unwrap_or_default();
        let mut ranges = BTreeMap::from([(identity.image_base, image)]);
        while !rest.is_empty() {
            let (Request::Read { ranges: asked }, Reply::Data { ranges: read, .. }) =
                (read_message(&mut rest)?, read_message(&mut rest)?)
            else {
                return Err(invalid());
            };
            for ((address, _), bytes) in asked.into_iter().zip(read) {
                // Of the ranges that start at one address, the longest holds the others.
                let held = ranges.entry(address).or_default();
                if let Some(bytes) = bytes.filter(|bytes| bytes.len() > held.len()) {
                    *held = bytes;
                }
            }
        }
        // Nothing holds a dump or runs it, whatever the game did when the dump was made.
        let status = Status {
            synced: false,
            hooked: false,
            mode: Mode::Run,
            ..status
        };
        Ok(Self {
            identity,
            status,
            ranges,
        })
    }

    fn range(&self, address: u32, length: u32) -> Option<Vec<u8>> {
        // A range can lie inside another, so every range that starts at the address or
        // before it is tried, the nearest first.
        let mut ranges = self.ranges.range(..=address).rev();
        ranges.find_map(|(start, bytes)| {
            let start = (address - start) as usize;
            let end = start.checked_add(length as usize)?;
            Some(bytes.get(start..end)?.to_vec())
        })
    }
}

impl Link for DumpLink {
    fn request(&mut self, request: &Request) -> io::Result<Reply> {
        Ok(match request {
            Request::Hello { .. } => Reply::Identity(self.identity.clone()),
            Request::Read { ranges } => Reply::Data {
                status: self.status,
                ranges: ranges
                    .iter()
                    .map(|&(address, length)| self.range(address, length))
                    .collect(),
            },
            _ => Reply::Error("a memory dump is read-only".into()),
        })
    }
}

#[cfg(test)]
pub mod tests {
    use std::io::Write;
    use std::net::TcpListener;

    use super::*;
    use crate::model::Model;
    use crate::world::Fields;

    const BASE: u32 = 0x0040_0000;
    const HEAP: u32 = 0x0250_0000;
    /// More reads than a test makes of one game. A test whose reads do not end fails at
    /// this many: the ranges that the game keeps of them would fill the memory.
    const READS: usize = 10_000;

    /// The status of a reply that the hook sent after this many updates.
    pub const fn status(updates: u32) -> Status {
        Status {
            synced: true,
            hooked: true,
            updates,
            mode: Mode::Run,
        }
    }

    /// The identity of a game whose executable has the size of the US one and the hash of
    /// no release.
    pub fn identity() -> Identity {
        Identity {
            version: VERSION,
            pid: 1,
            exe_path: "toy2.exe".into(),
            exe_sha256: [0; 32],
            image_base: BASE,
            image_size: 0x00A7_F000,
        }
    }

    /// A game with the hook whose memory is what a test wrote: the byte at each address.
    /// It keeps the ranges of every read and the other requests that it gets, and has the
    /// bytes of a write.
    pub struct Game {
        pub bytes: BTreeMap<u32, u8>,
        /// Where a byte that nothing wrote reads as 0. Anywhere else it cannot be read.
        pub zeros: Range<u32>,
        pub status: Status,
        pub reads: Vec<Vec<(u32, u32)>>,
        pub sent: Vec<Request>,
    }

    impl Default for Game {
        fn default() -> Self {
            Self {
                bytes: BTreeMap::new(),
                zeros: 0..0,
                status: status(0),
                reads: Vec::new(),
                sent: Vec::new(),
            }
        }
    }

    impl Game {
        pub fn write(&mut self, address: u32, bytes: &[u8]) {
            self.bytes.extend((address..).zip(bytes.iter().copied()));
        }

        /// Writes numbers into fields of a struct of the game at an address. The bytes of
        /// the struct that nothing has written are zero.
        pub fn put<const N: usize>(&mut self, address: u32, fields: &Fields<N>, numbers: [i32; N]) {
            for at in address..address + fields.size as u32 {
                self.bytes.entry(at).or_insert(0);
            }
            for (range, number) in fields.ranges.iter().zip(numbers) {
                let bytes = &number.to_le_bytes()[..range.len()];
                self.write(address + range.start as u32, bytes);
            }
        }

        /// Writes a number at a place, in the bytes that the model has for its type.
        pub fn set(&mut self, model: &Model, place: &str, number: i64) {
            let (address, ty) = model.typed(place, None).unwrap();
            let bytes = model.encode(&ty, &number.to_string()).unwrap();
            self.write(address, &bytes);
        }
    }

    impl Link for Game {
        fn request(&mut self, request: &Request) -> io::Result<Reply> {
            let Request::Read { ranges } = request else {
                if let Request::Write { ranges, .. } = request {
                    for (address, bytes) in ranges {
                        self.write(*address, bytes);
                    }
                }
                self.sent.push(request.clone());
                return Ok(Reply::Done(self.status));
            };
            self.reads.push(ranges.clone());
            assert!(self.reads.len() < READS, "the reads of a test do not end");
            let byte = |at| {
                let zero = || self.zeros.contains(&at).then_some(0);
                self.bytes.get(&at).copied().or_else(zero)
            };
            let bytes = |&(address, length): &(u32, u32)| (address..address + length).map(byte);
            let ranges = ranges.iter().map(|range| bytes(range).collect());
            Ok(Reply::Data {
                status: self.status,
                ranges: ranges.collect(),
            })
        }
    }

    /// The file of a dump of a held game: the image alone, or with a read behind it.
    fn file(reads: bool) -> Vec<u8> {
        let status = Status {
            mode: Mode::Hold,
            ..status(5)
        };
        let data = |ranges| Reply::Data { status, ranges };
        let mut file = Vec::new();
        write_message(&mut file, &Reply::Identity(identity())).unwrap();
        write_message(&mut file, &data(vec![Some(vec![0x4D, 0x5A, 0x90, 0x00])])).unwrap();
        if reads {
            // Two ranges that start at one address, and one that could not be read.
            let ranges = vec![(HEAP, 2), (HEAP, 6), (HEAP + 0x100, 4)];
            let read = vec![Some(vec![1, 2]), Some(vec![1, 2, 3, 4, 5, 6]), None];
            write_message(&mut file, &Request::Read { ranges }).unwrap();
            write_message(&mut file, &data(read)).unwrap();
        }
        file
    }

    fn read(reads: bool, ranges: Vec<(u32, u32)>) -> Vec<Option<Vec<u8>>> {
        let mut dump = DumpLink::load(&mut file(reads).as_slice()).unwrap();
        match dump.request(&Request::Read { ranges }).unwrap() {
            Reply::Data { status, ranges } => {
                // A dump has no hook and no hold, whatever the game had.
                let expected = Status {
                    synced: false,
                    hooked: false,
                    updates: 5,
                    mode: Mode::Run,
                };
                assert_eq!(status, expected);
                ranges
            }
            reply => panic!("{reply:?}"),
        }
    }

    #[test]
    fn reads_inside_the_image() {
        let ranges = read(false, vec![(BASE, 2), (BASE + 1, 3), (BASE + 4, 0)]);
        assert_eq!(
            ranges,
            [
                Some(vec![0x4D, 0x5A]),
                Some(vec![0x5A, 0x90, 0x00]),
                Some(vec![])
            ]
        );
    }

    #[test]
    fn reads_nothing_outside_the_image() {
        let ranges = vec![
            (BASE - 1, 2),
            (BASE + 3, 2),
            (BASE + 4, 1),
            (HEAP, 2),
            (u32::MAX, u32::MAX),
        ];
        assert_eq!(read(false, ranges), [None, None, None, None, None]);
    }

    #[test]
    fn reads_behind_the_image() {
        // A range that the dump holds, parts of it, and the image as before.
        let ranges = vec![(HEAP, 6), (HEAP, 2), (HEAP + 3, 3), (BASE + 1, 2)];
        let expected = [
            Some(vec![1, 2, 3, 4, 5, 6]),
            Some(vec![1, 2]),
            Some(vec![4, 5, 6]),
            Some(vec![0x5A, 0x90]),
        ];
        assert_eq!(read(true, ranges), expected);
        // What it does not hold: past the end of a range, before it, and the range that
        // could not be read.
        let ranges = vec![(HEAP + 3, 4), (HEAP - 1, 2), (HEAP + 0x100, 4)];
        assert_eq!(read(true, ranges), [None, None, None]);

        // A dump that ends inside a message is not read.
        let file = file(true);
        assert!(DumpLink::load(&mut &file[..file.len() - 1]).is_err());
    }

    #[test]
    fn a_failed_request_breaks_the_link() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut link = TcpLink::connect(listener.local_addr().unwrap().port()).unwrap();
        let (mut agent, _) = listener.accept().unwrap();
        // The length of a message that is too long, and then a reply.
        agent.write_all(&u32::MAX.to_le_bytes()).unwrap();
        write_message(&mut agent, &Reply::Error("late".into())).unwrap();

        let status = Request::Read { ranges: vec![] };
        assert_eq!(
            link.request(&status).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        // The reply that followed is not taken for the answer to the next request.
        assert!(link.request(&status).is_err());
    }
}
