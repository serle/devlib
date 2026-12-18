//! Where the providers this crate was run on differ in what a program sees
//! ([`ProviderFacts`]): what no call answers, so it was measured on the card.

use core::time::Duration;

use crate::abi::{ibv_event_type, ibv_wc_status};
use crate::facts::Provider;

/// How many low bits of a window's key are the program's tag ([`inc_rkey`](crate::inc_rkey)
/// counts them round): a peer that keeps a key reaches a later binding of the same window once
/// the tag comes round, after 256 binds.
pub const WINDOW_TAG_BITS: u32 = 8;

/// How long a request to a peer that answers nothing took to fail, on a reliable connection
/// with this `timeout` and `retry_cnt`: the least and the most of the samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeadPeer {
    /// [`ConnectSpec::timeout`](crate::ConnectSpec::timeout).
    pub timeout: u8,
    /// [`ConnectSpec::retry_cnt`](crate::ConnectSpec::retry_cnt).
    pub retry_cnt: u8,
    /// The shortest of the samples.
    pub least: Duration,
    /// The longest of the samples.
    pub most: Duration,
}

/// How a provider behaves where the verbs leave it open.
///
/// Each was measured with two ports of one card cabled together; no call of the library
/// answers any of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProviderFacts {
    /// The asynchronous event raised beside the `RETRY_EXC_ERR` of a request to a dead peer;
    /// `None` where the completion is the only word.
    pub dead_peer_event: Option<ibv_event_type>,
    /// How long that request took to fail.
    pub dead_peer: &'static [DeadPeer],
    /// A request posted on a pair that an error completion moved to the error state is flushed
    /// with `WR_FLUSH_ERR`. Where this is false, no completion comes of it unless the program
    /// asked for the pair's state (`ibv_query_qp`) between the error and the post: asking
    /// later does not bring it.
    pub flushes_after_error: bool,
    /// The pair's own access flags are checked. Where they are not, a peer's write is stopped
    /// by the registration's key alone.
    pub checks_pair_access: bool,
    /// The status and the vendor's code of a send that found no receive until its retries ran
    /// out.
    pub no_receive: (ibv_wc_status, u32),
    /// How long that took with three retries (`rnr_retry` 3) and the peer asking for 0.64 ms
    /// between them (`min_rnr_timer` 12): the least and the most of the samples.
    pub no_receive_took: (Duration, Duration),
    /// A registration may be given the key of one deregistered before it, so a peer that kept
    /// the old key reaches the new memory where the addresses meet.
    pub reuses_keys: bool,
}

impl ProviderFacts {
    /// `mlx5`, on a ConnectX-6 Lx.
    pub const MLX5: Self = Self {
        dead_peer_event: None,
        dead_peer: &[
            DeadPeer {
                timeout: 8,
                retry_cnt: 1,
                least: Duration::from_millis(436),
                most: Duration::from_millis(524),
            },
            DeadPeer {
                timeout: 14,
                retry_cnt: 7,
                least: Duration::from_millis(3526),
                most: Duration::from_millis(3731),
            },
        ],
        flushes_after_error: true,
        checks_pair_access: true,
        no_receive: (ibv_wc_status::RNR_RETRY_EXC_ERR, 0x87),
        no_receive_took: (Duration::from_micros(6_000), Duration::from_micros(6_900)),
        reuses_keys: true,
    };

    /// `irdma`, on an E810.
    pub const IRDMA: Self = Self {
        dead_peer_event: Some(ibv_event_type::QP_FATAL),
        dead_peer: &[
            DeadPeer {
                timeout: 8,
                retry_cnt: 1,
                least: Duration::from_millis(150),
                most: Duration::from_millis(174),
            },
            DeadPeer {
                timeout: 14,
                retry_cnt: 7,
                least: Duration::from_millis(648),
                most: Duration::from_millis(669),
            },
        ],
        flushes_after_error: false,
        checks_pair_access: false,
        no_receive: (ibv_wc_status::FATAL_ERR, 0x1_000b),
        no_receive_took: (Duration::from_millis(238), Duration::from_millis(248)),
        reuses_keys: false,
    };
}

impl Provider {
    /// How this provider behaves where the verbs leave it open; `None` for one this crate was
    /// not run on.
    #[must_use]
    pub const fn facts(self) -> Option<&'static ProviderFacts> {
        match self {
            Self::Mlx5 => Some(&ProviderFacts::MLX5),
            Self::Irdma => Some(&ProviderFacts::IRDMA),
            Self::Other(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::WINDOW_TAG_BITS;
    use crate::mw::inc_rkey;

    #[test]
    fn the_tag_comes_round_after_its_bits_and_leaves_the_rest_alone() {
        let first = 0x1234_56fe;
        let mut key = first;
        for n in 1..=1_u32 << WINDOW_TAG_BITS {
            key = inc_rkey(key);
            assert_eq!(key >> WINDOW_TAG_BITS, first >> WINDOW_TAG_BITS);
            assert_eq!(key == first, n == 1 << WINDOW_TAG_BITS);
        }
    }
}
