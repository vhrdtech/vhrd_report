//! Whom a report counts for.

use std::net::IpAddr;

/// Who a report counts for: an IPv4 address, or an IPv6 network of 64 bits.
///
/// It has no `Debug` and no `Display`, so no log can show one.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Address(Kind);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    V4([u8; 4]),
    /// The first half of the address.
    V6([u8; 8]),
}

impl From<IpAddr> for Address {
    fn from(address: IpAddr) -> Self {
        // an IPv4 client on an IPv6 socket is the same client
        match address.to_canonical() {
            IpAddr::V4(v4) => Self(Kind::V4(v4.octets())),
            IpAddr::V6(v6) => {
                let [a, b, c, d, e, f, g, h, ..] = v6.octets();
                Self(Kind::V6([a, b, c, d, e, f, g, h]))
            }
        }
    }
}
