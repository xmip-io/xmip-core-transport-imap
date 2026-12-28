# xmip-core-transport-imap

IMAP transport: the Internet Message Access Protocol, RFC 3501, the mailbox that stays on the server. One mail message is one Stream, its unique identifier (UID) in the mailbox beside it. A Receive Location collects from the mailbox its `mailbox` setting names, on the server its address names, and deletes what its receive cycle accepted; a Send Location appends a message to a mailbox, which is how Xmip files what a Message concluded where people read it. A technology of [xmip-core-transport](https://github.com/xmip-io/xmip-core-transport).

Both work on a session logged in once per server and kept (`transport::Pool`). A Receive Location collects on it with its mailbox selected once (`Client::selecting`), so a search in it sees what arrived since. An arrival's origin carries what the server knew, the UID last, `imap://server/INBOX/3`. The crate's `Session` is one client's worth of server over one mailbox, the far end of its tests and loopback; `Session::next_append` serves a depositor that keeps its session.

A Send Location appends to the mailbox its `mailbox` setting names, on the server its address names: it sends to the empty target (`Configured::own_target`, `transport::destination::OWN`), which `transport::destination::on_server` reads as that mailbox. A target naming another still wins — `Sent`, or `imap://host:143/Sent`, read by `net::Target` in [xmip-core-library-net](https://github.com/xmip-io/xmip-core-library-net) (ADR-0064, amendment 2026-11-10). The far end (`session.rs`) records each append under the mailbox its `APPEND` names first, read as RFC 3501 writes one: a quoted string with its escapes read or an atom (`wire::astring`), or a literal it asks for and reads in, as the client sends a mailbox a quoted string cannot carry; flags and a date after it are left alone.

## Acknowledgement

A message is consumed only after the runtime's whole receive cycle. A receive searches the mailbox for what is not flagged deleted (`UID SEARCH UNDELETED`) and hands each message back unread, named by its UID; its body is fetched whole with `UID FETCH BODY.PEEK[]` when the runtime first reads it, which leaves it unseen. `Accepted` flags it deleted (`UID STORE +FLAGS (\Deleted)`) unless `leave_in_place = true`, where it is left and remembered as a refused one is, and its receipt kept in Xmip Storage without end. `Refused` leaves it in the mailbox, unflagged and unseen: a refusal is not a consumption, and a Stream refused at a transport gate was never written to the Ledger, so the message is the only copy. The Location remembers it by its UID with the mailbox's `UIDVALIDITY` (`transport::Refused`) — while that holds, a UID names one message that never changes (RFC 3501 2.3.1.1) — and does not collect it again while it lies there; the memory is the node process's, so a node started again collects it once more. `Failed` leaves it as it was, and the next receive collects it again. Once every message of a receive has its verdict (`transport::together`), one `EXPUNGE` removes the accepted ones. A message is one IMAP literal, which the estate's IMAP wire reads whole, so its body is whole in memory, one message at a time.

IMAP has no locking, so `Transport::claims` answers `NoNativeClaim` (ADR-0024 clause 5): two Receive Locations on one mailbox both see a message until one expunges it, and the Journey identifier's deduplication keeps that honest.

## Security

- **The wire.** Where `tls` is on, the connection Xmip makes is in Xmip's own TLS (Transport Layer Security, `xmip-core-library-tls`) from its first byte, the server's certificate checked against the system's trust store for `tls_name`, or the address's host, before the login is said. It is in the clear when `tls` is left out, and so is a loopback's far end, `Session`.
- **What it presents.** A user's password in `LOGIN` (`Configured::FRAMES`, a login): the Location's own `secret`, or a Party's `password` identity, said by its presenter in [xmip-core-authenticate-password](https://github.com/xmip-io/xmip-core-authenticate-password) where the build links it (ADR-0019 clause 3, amendment 2026-12-04), beside the `user` setting or the user the identity names. The service links that presenter wherever it links imap (ADR-0019, amendment 2026-12-05). It is read as each session logs in (`transport::presenting::logged_in`), so a secret set or replaced reaches the next session and never a kept one; a Location naming no secret logs in with an empty password. A user or password a quoted string cannot carry, outside ASCII or holding a quote, a backslash or a control character, goes as a literal, its bytes sent only once the server's `+` continuation asks for them (RFC 3501 section 7.5). The password crosses the wire in the clear.
- **Not spoken yet.** `STARTTLS` on the clear port, 143, where `tls` takes the port that starts in TLS, 993 (RFC 8314), and `AUTHENTICATE` with a Simple Authentication and Security Layer (SASL) mechanism (open problem 278).

## The declaration

`src/declaration.rs` declares the settings and the scheme `imap`, which `Configured` reads; the crate builds with its `declaration` feature alone, as the capability's guide says: [The declaration](https://github.com/xmip-io/xmip-core-transport/blob/main/doc/adding-a-transport.md#the-declaration).

| setting | side | default | what it sets |
| --- | --- | --- | --- |
| `mailbox` | both | required | the mailbox collected from, or appended to |
| `user` | both | required | the user a Location logs in as |
| `leave_in_place` | receive | `false` | leaves an accepted message in the mailbox, received once |
| `tls` | both | off | connect in Xmip's TLS, the server's certificate checked against the system's trust store before anything is presented |
| `tls_name` | both | optional | the name the server's certificate is checked for; the address's host when left out |
| `timeout` | both | optional | the wait on a stalled server; unbounded if absent |

## Not built yet

- `IDLE`: a Receive Location polls its mailbox.
- Collecting from more than the one mailbox a Receive Location selects.

## Verification

The included workflow is manual-only and calls the versioned shared workflow at
`xmip-io/.github@v1`.
