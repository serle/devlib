//! A receive queue's packets split over two pools by length: [`Split`], and the refusal of
//! one the port does not offer, [`SplitNotOffered`].

use core::ffi::CStr;
use core::fmt;
use std::io;

use worldports::World;

use crate::abi;
use crate::mempool::Mempool;

/// `RTE_ETH_RX_OFFLOAD_BUFFER_SPLIT`: a receive queue splits each packet over several pools.
pub(crate) const BUFFER_SPLIT: u64 = 1 << 20;

/// `RTE_ETH_RX_OFFLOAD_SCATTER`: a packet may take a chain of buffers. A split packet is a
/// chain, and mlx5 refuses a split queue without it whose header pool's buffers cannot hold
/// a whole packet (`ENOMEM`, "Scatter offload is not configured").
pub(crate) const SCATTER: u64 = 1 << 13;

/// The drivers known to split at the first segment's length, by the name the port reports. No
/// query of a port says where its driver splits, so this is read from DPDK 25.11.3's source,
/// and a driver not in it is refused. Of the three that offer `BUFFER_SPLIT`, two do not:
///
/// | Driver | Where it splits |
/// |---|---|
/// | `mlx5_pci` | at `rx_seg[0].length` |
/// | `net_ice` | by protocol only: a first segment with no `proto_hdr` is refused at `rte_eth_dev_start` (`ice_rxtx.c:292-299`) |
/// | `net_bnxt` | at the first pool's buffer size, whatever the length (`bnxt_rxq.c:386`, `bnxt_hwrm.c:3045-3075`) |
const SPLIT_AT_LENGTH: [&CStr; 1] = [c"mlx5_pci"];

/// A receive queue's packets split over two pools by length.
///
/// The first [`header`](Self::header) bytes of each packet go in a buffer of the queue's
/// `pool`, the rest in one of [`rest`](Self::rest). A packet longer than `header` arrives as a
/// chain of two segments. One no longer than `header` has nothing for the second: a driver may
/// deliver it as one segment, or as two with the second empty, so a program reads the chain's
/// length (`nb_segs`, `next`) before it reaches for the rest. A ConnectX-6 Lx (`mlx5_pci`, DPDK
/// 25.11.3) was seen to deliver one segment.
///
/// The port must offer it ([`PortFacts`](crate::PortFacts): `buffer_split`, two segments or
/// more, a pool for each), by a driver known to split at a length: `buffer_split` also covers a
/// split by protocol (ice) and one at the pool's buffer size (bnxt). Splitting, and scattering a
/// packet over a chain, must each be offered per queue, or port-wide and enabled by the program
/// in the spec's `conf.rxmode.offloads` (`RTE_ETH_RX_OFFLOAD_BUFFER_SPLIT`,
/// `RTE_ETH_RX_OFFLOAD_SCATTER`). [`Port::start`](crate::Port::start) asks before configuring,
/// and refuses a split the port does not offer, typed ([`SplitNotOffered`]).
pub struct Split<'a, W: World> {
    /// How many bytes of each packet go to the first segment, at least 1.
    pub header: u16,
    /// The pool of the rest of each packet: the port holds a count of it.
    pub rest: &'a Mempool<W>,
}

impl<W: World> Clone for Split<'_, W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W: World> Copy for Split<'_, W> {}

impl<W: World> fmt::Debug for Split<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Split")
            .field("header", &self.header)
            .field("rest", &self.rest)
            .finish()
    }
}

/// Why a split receive queue was refused before any call that changes the port: the port does
/// not offer what the [`Split`] needs. The port's own answer, as
/// [`PortFacts`](crate::PortFacts) reads it, and its driver's.
///
/// [`Port::start`](crate::Port::start) answers it inside its
/// [`CreateError`](crate::CreateError); [`find_in`](Self::find_in) finds it:
///
/// ```no_run
/// # use devlib_dpdk::{CreateError, PortSpec, SplitNotOffered};
/// # fn refused<W: worldports::World>(e: CreateError<PortSpec<'_, W>>) {
/// if let Some(why) = SplitNotOffered::find_in(e.error()) {
///     println!("no split on port {}: {why}", why.port);
/// }
/// # }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
#[error(
    "port {port} does not offer a buffer split into two pools by length (offload offered: \
     {offered}, segments: {segments}, a pool for each: {multi_pools}, at a length: \
     {by_length}, for the queue: {split_per_queue}, scatter for the queue: {scatter}; a header of {header} bytes)"
)]
pub struct SplitNotOffered {
    /// The port.
    pub port: u16,
    /// Whether the port offers `RTE_ETH_RX_OFFLOAD_BUFFER_SPLIT` at all.
    pub offered: bool,
    /// The most segments a split makes.
    pub segments: u16,
    /// Whether each segment may come from its own pool.
    pub multi_pools: bool,
    /// Whether the driver is one known to split at `rx_seg[0].length` (mlx5). `false` for ice,
    /// which splits by protocol only, for bnxt, which splits at the first pool's buffer size,
    /// and for any driver not known.
    pub by_length: bool,
    /// Whether the queue may split: the port offers `RTE_ETH_RX_OFFLOAD_BUFFER_SPLIT` per
    /// queue, or the spec's `conf.rxmode.offloads` enables it port-wide.
    pub split_per_queue: bool,
    /// Whether the queue may scatter a packet over a chain, which a split packet is: the port
    /// offers `RTE_ETH_RX_OFFLOAD_SCATTER` per queue, or the spec's `conf.rxmode.offloads`
    /// enables it port-wide.
    pub scatter: bool,
    /// The header length asked for (0 is refused too).
    pub header: u16,
}

impl SplitNotOffered {
    /// The refusal inside `error`, where [`Port::start`](crate::Port::start) refused a split
    /// this way.
    #[must_use]
    pub fn find_in(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }
}

/// Why the port `info` describes cannot split a queue's packets by length after `header`
/// bytes, with `port_offloads` enabled port-wide; `None` where it can.
///
/// # Safety
///
/// `info.driver_name` is null or a C string, alive for the call.
pub(crate) unsafe fn split_refused(
    port: u16,
    info: &abi::rte_eth_dev_info,
    port_offloads: u64,
    header: u16,
) -> Option<SplitNotOffered> {
    let offered = info.rx_offload_capa & BUFFER_SPLIT != 0;
    let (segments, multi_pools) = (info.rx_seg_capa.max_nseg, info.rx_seg_capa.bits & 1 != 0);
    // SAFETY: the name is null or a C string alive for the call, by the contract.
    let driver = (!info.driver_name.is_null()).then(|| unsafe { CStr::from_ptr(info.driver_name) });
    let by_length = driver.is_some_and(|name| SPLIT_AT_LENGTH.contains(&name));
    // `rte_eth_rx_queue_setup` takes an offload offered per queue, or enabled on the port.
    let for_the_queue = info.rx_queue_offload_capa | port_offloads;
    let split_per_queue = for_the_queue & BUFFER_SPLIT != 0;
    let scatter = for_the_queue & SCATTER != 0;
    let offers = offered && segments >= 2 && multi_pools && by_length && split_per_queue && scatter;
    (!offers || header == 0).then_some(SplitNotOffered {
        port,
        offered,
        segments,
        multi_pools,
        by_length,
        split_per_queue,
        scatter,
        header,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A port's answer: a split and scatter offered, `per_queue` of them for a queue, two
    /// segments, a pool for each.
    fn offering(driver: &'static CStr, per_queue: u64) -> abi::rte_eth_dev_info {
        let mut info = abi::rte_eth_dev_info {
            driver_name: driver.as_ptr(),
            rx_offload_capa: BUFFER_SPLIT | SCATTER,
            rx_queue_offload_capa: per_queue,
            ..Default::default()
        };
        info.rx_seg_capa.max_nseg = 2;
        info.rx_seg_capa.bits = 1;
        info
    }

    fn asked(
        info: &abi::rte_eth_dev_info,
        port_offloads: u64,
        header: u16,
    ) -> Option<SplitNotOffered> {
        // SAFETY: every name here is a static C string.
        unsafe { split_refused(0, info, port_offloads, header) }
    }

    #[test]
    fn a_split_is_at_a_length_and_each_offload_is_the_queue_s_or_enabled() {
        let both = BUFFER_SPLIT | SCATTER;
        let mlx5 = offering(c"mlx5_pci", both);
        assert_eq!(asked(&mlx5, 0, 64), None);
        assert_eq!(asked(&mlx5, 0, 0).expect("a header of 0").header, 0);

        // An offload offered only port-wide: the spec enables it, or it is refused.
        for (per_queue, missing) in [(BUFFER_SPLIT, SCATTER), (SCATTER, BUFFER_SPLIT)] {
            let port_wide = offering(c"mlx5_pci", per_queue);
            let why = asked(&port_wide, 0, 64).expect("one is missing");
            assert_eq!(
                (why.split_per_queue, why.scatter),
                (missing != BUFFER_SPLIT, missing != SCATTER)
            );
            assert_eq!(asked(&port_wide, missing, 64), None);
        }

        // ice splits by protocol, bnxt at the pool's buffer size: refused with both enabled.
        for (driver, per_queue) in [(c"net_ice", BUFFER_SPLIT), (c"net_bnxt", 0)] {
            let info = offering(driver, per_queue);
            let why = asked(&info, both, 64).expect("not at a length");
            assert!(why.offered && why.multi_pools && why.split_per_queue && why.scatter);
            assert!(!why.by_length);
        }
        // bnxt offers neither offload per queue.
        let bnxt = asked(&offering(c"net_bnxt", 0), 0, 64).expect("port-wide only");
        assert!(!bnxt.split_per_queue && !bnxt.scatter);

        let mut none = offering(c"net_null", 0);
        none.rx_offload_capa = 0;
        assert!(!asked(&none, 0, 64).expect("not offered").offered);
    }
}
