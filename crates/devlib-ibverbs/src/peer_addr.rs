//! A reliable connection's peer, as one line of text: [`PeerAddr`].

use core::fmt;
use core::net::Ipv6Addr;
use core::str::FromStr;

use crate::connect::ConnectSpec;

/// The three values a pair is connected toward: the peer port's GID, the peer pair's number,
/// and the first packet sequence number the peer sends.
///
/// Its text is `gid/qpn/psn`, the GID as an IPv6 address (a RoCE v2 GID over IPv4 reads
/// `::ffff:10.0.0.2`), the numbers in decimal or as `0x` hex: `::ffff:10.0.0.2/0x1c4/4660`.
/// Each side prints its own and parses the other's, over whatever channel they share.
///
/// # Examples
///
/// ```
/// use devlib_ibverbs::{ConnectSpec, PeerAddr};
///
/// let peer: PeerAddr = "::ffff:10.0.0.2/0x1c4/4660".parse()?;
/// assert_eq!((peer.qp_num, peer.psn), (0x1c4, 4660));
/// assert_eq!(peer.to_string(), "::ffff:10.0.0.2/0x1c4/0x1234");
/// let spec = ConnectSpec { gid_index: 3, ..ConnectSpec::toward(&peer) };
/// assert_eq!(spec.peer_qp_num, 0x1c4);
///
/// // A queue pair number has 24 bits.
/// assert!("::1/0x1000000/0".parse::<PeerAddr>().is_err());
/// assert!("::1/+1/0".parse::<PeerAddr>().is_err());
/// assert!("::1/0x+1/0".parse::<PeerAddr>().is_err());
/// # Ok::<(), devlib_ibverbs::PeerAddrError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PeerAddr {
    /// The peer port's GID.
    pub gid: [u8; 16],
    /// The peer pair's number. A parse keeps it below 2^24; a value built by hand is the
    /// caller's to keep there, and the card reads only the low 24 bits.
    pub qp_num: u32,
    /// The first packet sequence number the peer sends: below 2^24, as `qp_num`.
    pub psn: u32,
}

/// Why a [`PeerAddr`]'s text did not parse.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PeerAddrError {
    /// The text is not three parts joined by `/`.
    #[error("a peer address is `gid/qpn/psn`")]
    Shape,
    /// The first part is no IPv6 address.
    #[error("the GID `{0}` is no IPv6 address")]
    Gid(String),
    /// A number does not parse, or does not fit in 24 bits.
    #[error("the {which} `{text}` is no number below 2^24")]
    Number {
        /// `qpn` or `psn`.
        which: &'static str,
        /// The part as given.
        text: String,
    },
}

/// The largest queue pair number, and packet sequence number: both have 24 bits.
const MAX: u32 = (1 << 24) - 1;

impl FromStr for PeerAddr {
    type Err = PeerAddrError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.trim().split('/');
        let (Some(gid), Some(qpn), Some(psn), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(PeerAddrError::Shape);
        };
        let gid = gid
            .parse::<Ipv6Addr>()
            .map_err(|_| PeerAddrError::Gid(gid.to_owned()))?;
        Ok(Self {
            gid: gid.octets(),
            qp_num: number("qpn", qpn)?,
            psn: number("psn", psn)?,
        })
    }
}

/// A 24-bit number in decimal or `0x` hex.
fn number(which: &'static str, text: &str) -> Result<u32, PeerAddrError> {
    // `from_str_radix` takes a leading `+`; a peer address has none.
    let parsed = match text.strip_prefix("0x") {
        Some(hex) if !hex.starts_with('+') => u32::from_str_radix(hex, 16).ok(),
        Some(_) => None,
        None if !text.starts_with('+') => text.parse().ok(),
        None => None,
    };
    parsed
        .filter(|n| *n <= MAX)
        .ok_or_else(|| PeerAddrError::Number {
            which,
            text: text.to_owned(),
        })
}

impl fmt::Display for PeerAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let gid = Ipv6Addr::from(self.gid);
        write!(f, "{gid}/{:#x}/{:#x}", self.qp_num, self.psn)
    }
}

impl ConnectSpec {
    /// The default connection toward `peer`: its GID, pair and first sequence number, with the
    /// rest of [`ConnectSpec::default`]; this side's own `gid_index` and `psn` are the
    /// caller's to set.
    #[must_use]
    pub fn toward(peer: &PeerAddr) -> Self {
        Self {
            peer_gid: peer.gid,
            peer_qp_num: peer.qp_num,
            peer_psn: peer.psn,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_round_trips_and_each_bad_part_is_named() {
        let peer: PeerAddr = "fe80::1/17/0x10".parse().expect("parses");
        assert_eq!(peer.gid[0..2], [0xfe, 0x80]);
        assert_eq!(peer.to_string().parse::<PeerAddr>(), Ok(peer));
        assert_eq!("::1/2".parse::<PeerAddr>(), Err(PeerAddrError::Shape));
        assert_eq!("::1/2/3/4".parse::<PeerAddr>(), Err(PeerAddrError::Shape));
        assert!(matches!(
            "10.0.0.2/1/1".parse::<PeerAddr>(),
            Err(PeerAddrError::Gid(_))
        ));
        assert!(matches!(
            "::1/1/0xffffff1".parse::<PeerAddr>(),
            Err(PeerAddrError::Number { which: "psn", .. })
        ));
        assert_eq!(
            "::1/0xffffff/16777215"
                .parse::<PeerAddr>()
                .map(|p| p.qp_num),
            Ok(MAX)
        );
    }
}
