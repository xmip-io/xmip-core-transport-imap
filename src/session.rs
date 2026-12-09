//! The server's side of one session: what a test puts at the far end, and
//! what a Location that hands mail to an IMAP client directly runs.
//!
//! One mailbox, in memory, one client at a time. `LOGIN`, `SELECT`,
//! `SEARCH`, `FETCH n BODY[]` (or `BODY.PEEK[]`), `STORE +FLAGS (\Deleted)`,
//! each by sequence number or by `UID`, `EXPUNGE`, `APPEND`, `NOOP`,
//! `CAPABILITY`, `LOGOUT` — the commands a collector and a depositor use,
//! a `SELECT` announcing `UIDVALIDITY 1` (its UIDs are never reused),
//! and no folder tree, no IDLE, no search grammar: every search answers the
//! messages not flagged deleted.

use std::fmt::NumBuffer;
use std::io::{BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::ops::Deref;
use std::time::Duration;

use net::ceiling;
use net::{MAX_BODY, read};
use transport::error::{Result, TransportError, classify, protocol_error};
use transport::socket;
use transport::taken::Taken;

use crate::wire;

/// What the client did, as [`Session::serve`] reports it at the end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Served {
    /// What the mailbox holds after the session.
    pub mailbox: Vec<Vec<u8>>,
    /// What the client appended, in order.
    pub appended: Vec<Taken>,
}

/// One message the mailbox holds.
#[derive(Debug)]
struct Held {
    body: Vec<u8>,
    /// Its UID, which an expunge does not renumber.
    uid: u32,
    /// Flagged `\Deleted`: gone at the next `EXPUNGE`.
    deleted: bool,
}

/// One client's session with the mailbox.
#[derive(Debug)]
pub struct Session {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    peer: String,
    /// The mailbox, in sequence order.
    held: Vec<Held>,
    /// The UID the next append gets: never one given before.
    next_uid: u32,
    appended: Vec<Taken>,
}

impl Session {
    /// Accept one client on `listener`, greet it, and serve `mailbox`.
    ///
    /// # Errors
    /// Where the connection could not be accepted, or `mailbox` holds more
    /// messages than a UID numbers.
    pub fn accept(
        listener: &TcpListener,
        mailbox: Vec<Vec<u8>>,
        timeout: Option<Duration>,
    ) -> Result<Self> {
        let (stream, peer) = socket::accept_tcp(listener, timeout)?;
        let (reader, writer) = socket::split(stream)?;
        #[expect(
            clippy::map_err_ignore,
            reason = "a TryFromIntError says only that the count did not fit, which the \
                      message says"
        )]
        let count = u32::try_from(mailbox.len()).map_err(|_| {
            TransportError::permanent("a mailbox of more messages than a UID numbers")
        })?;
        let held = mailbox
            .into_iter()
            .zip(1..=count)
            .map(|(body, uid)| Held {
                body,
                uid,
                deleted: false,
            })
            .collect();
        let mut session = Self {
            reader,
            writer,
            peer: peer.to_string(),
            held,
            next_uid: count.saturating_add(1),
            appended: Vec::new(),
        };
        session.write(b"* OK xmip ready\r\n")?;
        Ok(session)
    }

    /// Serve the client until it logs out or drops.
    ///
    /// # Errors
    /// Where the connection broke mid-command.
    pub fn serve(mut self) -> Result<Served> {
        self.serve_until(false)?;
        Ok(self.finish())
    }

    /// Serve the client until it appends a message, and that message:
    /// what a depositor that keeps its session between messages is served
    /// with. `None` where it logged out or dropped first.
    ///
    /// # Errors
    /// Where the connection broke mid-command.
    pub fn next_append(&mut self) -> Result<Option<Taken>> {
        let before = self.appended.len();
        self.serve_until(true)?;
        Ok(self.appended.get(before).cloned())
    }

    /// Serve commands until the client logs out or drops, or — where
    /// `one_append` — has appended one message.
    fn serve_until(&mut self, one_append: bool) -> Result<()> {
        loop {
            let Some(mut line) = read::line(&mut self.reader)? else {
                return Ok(());
            };
            // A command argument sent as a literal — a password with a quote
            // in it — is asked for with `+` and read in. APPEND aside: its
            // literal is the message, read where APPEND is served.
            let appending = line.to_ascii_uppercase().contains(" APPEND ");
            while !appending && let Some(length) = wire::literal_length(&line)? {
                let command = line.len().saturating_add(length);
                ceiling::within(command, MAX_BODY, "Xmip reads in one command")?;
                self.write(b"+ go ahead\r\n")?;
                let bytes = wire::read_literal(&mut self.reader, length)?;
                let argument = String::from_utf8(bytes).map_err(|e| {
                    protocol_error(format!("a literal argument that is not UTF-8: {e}"))
                })?;
                let rest = wire::line(&mut self.reader)?;
                let open = line.rfind('{').unwrap_or(line.len());
                line.truncate(open);
                line.push_str(&argument);
                line.push_str(&rest);
            }
            let mut words = line.splitn(3, ' ');
            let tag = words.next().unwrap_or("*").to_string();
            let mut verb = words.next().unwrap_or("").to_ascii_uppercase();
            let mut argument = words.next().unwrap_or("").to_string();
            // `UID` names messages by UID rather than sequence number.
            let by_uid = verb == "UID";
            if by_uid {
                let (inner, rest) = argument.split_once(' ').unwrap_or((&argument, ""));
                (verb, argument) = (inner.to_ascii_uppercase(), rest.to_string());
            }
            match verb.as_str() {
                "CAPABILITY" => {
                    self.write(b"* CAPABILITY IMAP4rev1\r\n")?;
                    self.ok(&tag, "capability")?;
                }
                "LOGIN" | "NOOP" => self.ok(&tag, &verb.to_ascii_lowercase())?,
                "SELECT" | "EXAMINE" => {
                    let count = self.held.iter().filter(|held| !held.deleted).count();
                    self.write(format!("* {count} EXISTS\r\n").as_bytes())?;
                    // One mailbox whose UIDs are never reused.
                    self.write(b"* OK [UIDVALIDITY 1] UIDs valid\r\n")?;
                    self.ok(&tag, "selected")?;
                }
                "SEARCH" => {
                    let found = self.search(by_uid);
                    self.write(found.as_bytes())?;
                    self.ok(&tag, "search done")?;
                }
                "FETCH" => self.fetch(&tag, &argument, by_uid)?,
                "STORE" => {
                    let deleting = argument.contains("\\Deleted");
                    match named(&mut self.held, &argument, by_uid) {
                        Some((_, held)) => {
                            held.deleted |= deleting;
                            self.ok(&tag, "stored")?;
                        }
                        None => self.no(&tag, "no such message")?,
                    }
                }
                "EXPUNGE" => {
                    self.held.retain(|held| !held.deleted);
                    self.ok(&tag, "expunged")?;
                }
                "APPEND" => {
                    self.append(&tag, &argument)?;
                    if one_append {
                        return Ok(());
                    }
                }
                "LOGOUT" => {
                    self.write(b"* BYE\r\n")?;
                    self.ok(&tag, "bye")?;
                    return Ok(());
                }
                _ => self.write(format!("{tag} BAD unknown command\r\n").as_bytes())?,
            }
        }
    }

    /// The message `argument` names, whole, its literal written from where
    /// the mailbox holds it.
    fn fetch(&mut self, tag: &str, argument: &str, by_uid: bool) -> Result<()> {
        let Some((n, held)) = named(&self.held, argument, by_uid) else {
            return self.no(tag, "no such message");
        };
        let opened = format!(
            "* {n} FETCH (UID {} BODY[] {{{}}}\r\n",
            held.uid,
            held.body.len()
        );
        write(&mut self.writer, opened.as_bytes())?;
        write(&mut self.writer, &held.body)?;
        write(&mut self.writer, b")\r\n")?;
        self.ok(tag, "fetched")
    }

    /// The mailbox an APPEND names first (RFC 3501 6.3.11) — a quoted
    /// string or an atom on the line, or a literal asked for and read in —
    /// then the message, the literal its line ends with; flags and a date
    /// between them are left alone. The one mailbox served holds it, and
    /// its origin says where it was put.
    fn append(&mut self, tag: &str, argument: &str) -> Result<()> {
        let (named, rest) = if let Some((named, rest)) = wire::astring(argument) {
            (named, rest.to_string())
        } else {
            let Some(length) = wire::literal_length(argument)? else {
                return self.no(tag, "append needs a mailbox");
            };
            self.write(b"+ go ahead\r\n")?;
            let named = String::from_utf8(wire::read_literal(&mut self.reader, length)?)
                .map_err(|e| protocol_error(format!("a mailbox that is not UTF-8: {e}")))?;
            (named, wire::line(&mut self.reader)?)
        };
        let Some(length) = wire::literal_length(&rest)? else {
            return self.no(tag, "append needs a literal");
        };
        self.write(b"+ go ahead\r\n")?;
        let message = wire::read_literal(&mut self.reader, length)?;
        wire::line(&mut self.reader)?;
        self.held.push(Held {
            body: message.clone(),
            uid: self.next_uid,
            deleted: false,
        });
        self.next_uid = self.next_uid.saturating_add(1);
        let origin = format!("imap://{}/{named}/{}", self.peer, self.held.len());
        self.appended.push(Taken::new(origin, message));
        self.ok(tag, "appended")
    }

    /// The untagged `SEARCH` response, written once: every message not
    /// flagged deleted, by UID where `by_uid`, as a search answers; every
    /// search here is `UNDELETED`.
    fn search(&self, by_uid: bool) -> String {
        let mut line = String::from("* SEARCH ");
        let found = (1usize..).zip(&self.held).filter(|(_, held)| !held.deleted);
        for (at, (n, held)) in found.enumerate() {
            if at > 0 {
                line.push(' ');
            }
            if by_uid {
                line.push_str(held.uid.format_into(&mut NumBuffer::new()));
            } else {
                line.push_str(n.format_into(&mut NumBuffer::new()));
            }
        }
        line.push_str("\r\n");
        line
    }

    fn finish(self) -> Served {
        Served {
            mailbox: self.held.into_iter().map(|held| held.body).collect(),
            appended: self.appended,
        }
    }

    fn ok(&mut self, tag: &str, text: &str) -> Result<()> {
        self.write(format!("{tag} OK {text}\r\n").as_bytes())
    }

    fn no(&mut self, tag: &str, text: &str) -> Result<()> {
        self.write(format!("{tag} NO {text}\r\n").as_bytes())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        write(&mut self.writer, bytes)
    }
}

/// The message `argument` names first — by UID where `by_uid`, else by
/// sequence number — with its sequence number, where one not flagged
/// deleted has it: borrowed to be read or changed, as `held` is.
fn named<H: Deref<Target = Held>>(
    held: impl IntoIterator<Item = H>,
    argument: &str,
    by_uid: bool,
) -> Option<(usize, H)> {
    let number: u32 = argument.split(' ').next()?.parse().ok()?;
    let mut held = held.into_iter();
    let (n, message) = if by_uid {
        (1..).zip(held).find(|(_, message)| message.uid == number)?
    } else {
        let n = usize::try_from(number).ok()?;
        (n, held.nth(n.checked_sub(1)?)?)
    };
    (!message.deleted).then_some((n, message))
}

/// `bytes` written whole to the client.
fn write(writer: &mut TcpStream, bytes: &[u8]) -> Result<()> {
    writer
        .write_all(bytes)
        .map_err(|e| classify("writing a response", &e))?;
    writer
        .flush()
        .map_err(|e| classify("flushing a response", &e))
}
