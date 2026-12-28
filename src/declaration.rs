//! This technology's declaration: the transport guide's "The declaration",
//! `module/core/capability/transport/doc/adding-a-transport.md`.

use xcore::settings::{Applies, Kind, Presence, Setting, Settings};

/// Every setting a Location takes beyond its address, the server's host
/// and port: where a Location logs in.
pub const SETTINGS: &Settings = &Settings {
    technology: env!("CARGO_PKG_NAME"),
    settings: &[
        Setting {
            name: "mailbox",
            kind: Kind::Text,
            presence: Presence::Required,
            meaning: "The mailbox a Location collects from, or appends to unless the \
                      target names another.",
            applies: Applies::Both,
        },
        Setting {
            name: "user",
            kind: Kind::Text,
            presence: Presence::Required,
            meaning: "The user a Location logs in as; its password is the Location's \
                      secret.",
            applies: Applies::Both,
        },
        transport::LEAVE_IN_PLACE,
        transport::TLS,
        transport::TLS_NAME,
        transport::configured::timeout(
            Applies::Both,
            None,
            "How long a server that stops mid-response is waited on; unbounded \
             when left out.",
        ),
    ],
};

/// This technology's schemes, as [`transport::Configured::SCHEMES`] defines
/// them.
pub const SCHEMES: &[&str] = &["imap"];
