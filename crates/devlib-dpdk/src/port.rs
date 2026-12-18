//! A started port, owned and counted: [`Port`], declared by a [`PortSpec`].

use core::ffi::{c_int, c_uint};
use core::fmt;
use core::iter;
use core::ptr;
use std::io;

use devlib::errno::{EBUSY, EINVAL, EIO, EPERM};
use devlib::lease::Ended;
use devlib::{Binds, Counted, Creator, EndRefusal, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{
    Bound, rte_eth_dev_close, rte_eth_dev_configure, rte_eth_dev_info_get,
    rte_eth_dev_rx_queue_start, rte_eth_dev_rx_queue_stop, rte_eth_dev_start, rte_eth_dev_stop,
    rte_eth_rx_queue_setup, rte_eth_tx_queue_setup,
};
use crate::eal::Eal;
use crate::error::{CloseError, CreateError, DestroyError, NotEnded};
use crate::mempool::Mempool;
use crate::split::{BUFFER_SPLIT, SCATTER, Split, split_refused};

/// What a port says it can do (`rte_eth_dev_info_get`), as far as the sharing design reads it.
///
/// A driver's multi-packet receive queue (mlx5's `mprq_en`, a device argument) is not
/// reported here: it puts many packets in one buffer, so no packet's buffer is its own, and
/// devlib never asks for it. Nor are attached external buffers offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PortFacts {
    /// The port splits a packet over several pools (`RTE_ETH_RX_OFFLOAD_BUFFER_SPLIT`),
    /// header in one and payload in another.
    pub buffer_split: bool,
    /// The most segments a split makes (0 where there is no split).
    pub split_segments: u16,
    /// Each segment may come from its own pool.
    pub split_multi_pools: bool,
    /// A segment may start at an offset into its buffer.
    pub split_offset_allowed: bool,
    /// The offset's alignment, as a power of two.
    pub split_offset_align_log2: u8,
    /// The most receive queues.
    pub max_rx_queues: u16,
    /// As `max_rx_queues`, for transmit.
    pub max_tx_queues: u16,
    /// The smallest receive buffer, in bytes.
    pub min_rx_bufsize: u32,
    /// The longest packet received, in bytes.
    pub max_rx_pktlen: u32,
    /// Every receive offload the port offers (`RTE_ETH_RX_OFFLOAD_*` bits).
    pub rx_offloads: u64,
}

/// A receive queue, declared: how many descriptors, and the pool its packets come from.
pub struct RxQueue<'a, W: World> {
    /// How many descriptors the queue has; the driver may round it.
    pub descriptors: u16,
    /// The NUMA node of the queue's memory; `None` for the port's own.
    pub node: Option<u32>,
    /// The driver's options; `None` for its defaults.
    pub conf: Option<&'a abi::rte_eth_rxconf>,
    /// The pool the queue fills its descriptors from: the port holds a count of it. With a
    /// [`split`](Self::split), the pool of each packet's first segment.
    pub pool: &'a Mempool<W>,
    /// Each packet split over two pools by length (`RTE_ETH_RX_OFFLOAD_BUFFER_SPLIT`); `None`
    /// for one buffer a packet.
    pub split: Option<Split<'a, W>>,
}

/// A transmit queue, declared.
#[derive(Clone, Copy)]
pub struct TxQueue<'a> {
    /// How many descriptors the queue has; the driver may round it.
    pub descriptors: u16,
    /// The NUMA node of the queue's memory; `None` for the port's own.
    pub node: Option<u32>,
    /// The driver's options; `None` for its defaults.
    pub conf: Option<&'a abi::rte_eth_txconf>,
}

/// A port, declared: which, how it is configured, and its queues, numbered from 0 in order.
pub struct PortSpec<'a, W: World> {
    /// The port's number.
    pub id: u16,
    /// How the port is configured.
    pub conf: &'a abi::rte_eth_conf,
    /// The receive queues.
    pub rx: &'a [RxQueue<'a, W>],
    /// The transmit queues.
    pub tx: &'a [TxQueue<'a>],
}

impl<W: World> fmt::Debug for RxQueue<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RxQueue")
            .field("descriptors", &self.descriptors)
            .field("node", &self.node)
            .field("conf", &self.conf.is_some())
            .field("pool", &self.pool)
            .field("split", &self.split)
            .finish()
    }
}

impl fmt::Debug for TxQueue<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TxQueue")
            .field("descriptors", &self.descriptors)
            .field("node", &self.node)
            .field("conf", &self.conf.is_some())
            .finish()
    }
}

impl<W: World> fmt::Debug for PortSpec<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PortSpec")
            .field("id", &self.id)
            .field("rx", &self.rx)
            .field("tx", &self.tx)
            .finish_non_exhaustive()
    }
}

/// The started port a [`Port`] counts.
struct Started<W: World> {
    id: u16,
    stop: Bound<W, One<rte_eth_dev_stop>>,
    close: Bound<W, One<rte_eth_dev_close>>,
    /// The pools of the receive queues: the queues hold packets of them until the close.
    pools: Vec<Mempool<W>>,
    /// The environment: held so it is not cleaned up while the port is open.
    eal: Eal<W>,
}

impl<W: World> Undo for Started<W> {
    const WHAT: &str = "DPDK port";
    type World = W;
    fn world(&self) -> &W {
        self.stop.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the last count is going, so no burst runs on the port; this process
        // started it, and owns its number.
        let _code = unsafe { self.stop.always().rte_eth_dev_stop(self.id) };
        // SAFETY: as above; the port is stopped and its number is not used again.
        let _code = unsafe { self.close.always().rte_eth_dev_close(self.id) };
        self.eal.release_port(self.id);
        // The close releases the port and its queues whatever the driver answers, so the
        // pools' packets are back with them.
        Undone::Done
    }
}

/// A port, configured, its queues set up, and started: owned and counted. The last count stops
/// and closes it, which gives its queues' packets back to their pools.
///
/// It holds a count of each receive queue's [`Mempool`] and of the [`Eal`], so neither ends
/// under it. `Clone` adds a count: a thread that bursts on the port holds one, so the port is
/// not closed under its burst. One `Port` a port number in an environment: a second is refused
/// `EBUSY`. DPDK starts one environment in a process, so on the real library that is one in
/// the process, whichever world asks; simulated worlds each have an environment, and so ports,
/// of their own. A drop in a forked child calls nothing.
///
/// The bursts are the catalogue's (`rx_burst`, `tx_burst`) on [`id`](Self::id).
pub struct Port<W: World> {
    counted: Counted<Started<W>>,
}

impl<W: World> Port<W> {
    /// Configures port `spec.id` with `spec`'s queues, sets each queue up and starts the port.
    ///
    /// A port that fails past its configure is closed (`rte_eth_dev_close`): its queues give
    /// back what they held, and the driver releases the port, so its number names no port
    /// (`ENODEV`) until it is probed again. One refused before the configure, or by it, is left
    /// as it was.
    ///
    /// # Errors
    ///
    /// Refused before any call, with `EBUSY`: another `Port` of this number is open in
    /// `eal`'s environment; with `EINVAL`: more than `u16::MAX` queues one way; with `EPERM`: in a process
    /// that did not start the EAL or make each pool (a forked child). A queue with a [`Split`] the
    /// port does not offer is refused after `rte_eth_dev_info_get` and before the configure, with
    /// [`SplitNotOffered`](crate::SplitNotOffered) as the error's inner error (kind `Unsupported`;
    /// [`SplitNotOffered::find_in`](crate::SplitNotOffered::find_in)). Otherwise the first refusal
    /// among the calls, as its negated errno said it: `EINVAL` for a configuration the driver does
    /// not take, `ENOMEM`, `EIO`, `ENOTSUP`. The spec comes back in the error.
    ///
    /// # Safety
    ///
    /// The EAL `eal` counts is this world's, and nothing else in the process configures,
    /// starts, stops or closes port `spec.id` while the `Port` lives. Every pointer inside
    /// `spec.conf` and each queue's `conf` (an RSS key, buffer-split segments, extra pools) is
    /// valid for the calls, and any pool such a pointer names outlives the port.
    #[track_caller]
    pub unsafe fn start<'a, T>(
        lib: &Bound<W, T>,
        eal: &Eal<W>,
        spec: PortSpec<'a, W>,
    ) -> Result<Self, CreateError<PortSpec<'a, W>>>
    where
        T: Binds<rte_eth_dev_configure>
            + Binds<rte_eth_rx_queue_setup>
            + Binds<rte_eth_tx_queue_setup>
            + Binds<rte_eth_dev_start>
            + Binds<rte_eth_dev_stop>
            + Binds<rte_eth_dev_close>
            + Binds<rte_eth_dev_info_get>,
    {
        let (Ok(rx), Ok(tx)) = (u16::try_from(spec.rx.len()), u16::try_from(spec.tx.len())) else {
            return Err(refused(rte_eth_dev_configure::ENTRY, spec, EINVAL.get()));
        };
        let pools = spec.rx.iter().flat_map(|queue| {
            iter::once(queue.pool.creator()).chain(queue.split.map(|split| split.rest.creator()))
        });
        let Some(creator) = Creator::over(lib.world(), iter::once(eal.creator()).chain(pools))
        else {
            return Err(refused(rte_eth_dev_configure::ENTRY, spec, EPERM.get()));
        };
        if !eal.claim_port(spec.id) {
            return Err(refused(rte_eth_dev_configure::ENTRY, spec, EBUSY.get()));
        }
        // A refusal past the configure closes the port: its queues give their packets back,
        // and no driver state of this attempt is left for the next one.
        let close = |id| {
            // SAFETY: the port is this owner's (claimed above) and not started.
            let _code = unsafe { lib.always().rte_eth_dev_close(id) };
            eal.release_port(id);
        };
        // A split the port does not offer is refused before the port is changed; the driver's
        // defaults are the base of a split queue's options where the spec gives none.
        let mut info = abi::rte_eth_dev_info::default();
        if spec.rx.iter().any(|queue| queue.split.is_some()) {
            // SAFETY: the port is this owner's and `info` is valid for the write.
            let code = unsafe { lib.rte_eth_dev_info_get(spec.id, &raw mut info) };
            if code != 0 {
                eal.release_port(spec.id);
                return Err(refused(rte_eth_dev_info_get::ENTRY, spec, -code));
            }
            let refusal = spec.rx.iter().find_map(|queue| {
                let split = queue.split?;
                // SAFETY: `info` is the driver's answer, its name alive while the EAL is.
                unsafe { split_refused(spec.id, &info, spec.conf.rxmode.offloads, split.header) }
            });
            if let Some(why) = refusal {
                eal.release_port(spec.id);
                return Err(CreateError {
                    entry: rte_eth_rx_queue_setup::ENTRY,
                    spec,
                    source: io::Error::new(io::ErrorKind::Unsupported, why),
                });
            }
        }
        // SAFETY: the port is this owner's (claimed above, and by the contract); `conf` and
        // what it points to are valid for the call.
        let code = unsafe { lib.rte_eth_dev_configure(spec.id, rx, tx, spec.conf) };
        if code < 0 {
            eal.release_port(spec.id);
            return Err(refused(rte_eth_dev_configure::ENTRY, spec, -code));
        }
        for (queue, at) in spec.rx.iter().zip(0_u16..) {
            // A split queue's segments, and its options naming them: alive for the call, which
            // copies them.
            let mut segments = queue.split.map(|split| {
                [
                    abi::rte_eth_rxseg {
                        split: abi::rte_eth_rxseg_split {
                            mp: queue.pool.as_ptr(),
                            length: split.header,
                            offset: 0,
                            proto_hdr: 0,
                        },
                    },
                    abi::rte_eth_rxseg {
                        split: abi::rte_eth_rxseg_split {
                            mp: split.rest.as_ptr(),
                            length: 0,
                            offset: 0,
                            proto_hdr: 0,
                        },
                    },
                ]
            });
            let split_conf = segments.as_mut().map(|segments| {
                let mut conf = queue.conf.copied().unwrap_or(info.default_rxconf);
                // Scatter too: the packet is a chain. Each only where the port offers it per
                // queue: one offered port-wide is the spec's to enable (checked above).
                conf.offloads |= info.rx_queue_offload_capa & (BUFFER_SPLIT | SCATTER);
                conf.rx_seg = segments.as_mut_ptr();
                conf.rx_nseg = 2;
                conf
            });
            let (conf, pool) = match &split_conf {
                // The pools are the segments': the call is given none of its own.
                Some(conf) => (ptr::from_ref(conf), ptr::null_mut()),
                None => (
                    queue.conf.map_or(ptr::null(), ptr::from_ref),
                    queue.pool.as_ptr(),
                ),
            };
            // SAFETY: the port is configured with this queue; every pool outlives the port,
            // which holds a count of it from here; `conf` and the segments it names are valid
            // for the call.
            let code = unsafe {
                lib.rte_eth_rx_queue_setup(
                    spec.id,
                    at,
                    queue.descriptors,
                    node(queue.node),
                    conf,
                    pool,
                )
            };
            if code < 0 {
                close(spec.id);
                return Err(refused(rte_eth_rx_queue_setup::ENTRY, spec, -code));
            }
        }
        for (queue, at) in spec.tx.iter().zip(0_u16..) {
            let conf = queue.conf.map_or(ptr::null(), ptr::from_ref);
            // SAFETY: the port is configured with this queue; `conf` is valid for the call.
            let code = unsafe {
                lib.rte_eth_tx_queue_setup(spec.id, at, queue.descriptors, node(queue.node), conf)
            };
            if code < 0 {
                close(spec.id);
                return Err(refused(rte_eth_tx_queue_setup::ENTRY, spec, -code));
            }
        }
        // SAFETY: every queue the port was configured with is set up.
        let code = unsafe { lib.rte_eth_dev_start(spec.id) };
        if code < 0 {
            close(spec.id);
            return Err(refused(rte_eth_dev_start::ENTRY, spec, -code));
        }
        Ok(Self {
            counted: Counted::with_creator(
                Started {
                    id: spec.id,
                    stop: lib.only::<rte_eth_dev_stop>(),
                    close: lib.only::<rte_eth_dev_close>(),
                    pools: spec
                        .rx
                        .iter()
                        .flat_map(|queue| {
                            iter::once(queue.pool.clone())
                                .chain(queue.split.map(|split| split.rest.clone()))
                        })
                        .collect(),
                    eal: eal.clone(),
                },
                creator,
            ),
        })
    }

    /// Stops receive queue `queue`: the driver stops its ring and frees the packets in it to
    /// their pool. It answers whose word that free is ([`Ended`]):
    ///
    /// | Answer | Origin |
    /// |---|---|
    /// | 0 (also for a queue already stopped) | [`Ended::DestroyAcked`]: the driver stopped the queue, and the device no longer reaches its buffers |
    /// | `-EIO`: the device was removed | [`Ended::Synthesized`]: the driver freed the buffers in software, with no word from the device |
    ///
    /// # Errors
    ///
    /// The driver's refusal, nothing changed: `ENOTSUP` for a driver with no per-queue stop,
    /// `EINVAL` for a hairpin or unknown queue.
    ///
    /// A stopped queue stays stopped only while the port is not restarted: mlx5 ignores
    /// `rx_deferred_start`, so a port start restarts every queue and refills the stopped one's
    /// ring. [`Port`] offers no restart, reset or reconfigure, and a second `Port::start` of
    /// the number is refused while this value lives.
    ///
    /// # Safety
    ///
    /// No burst runs on the queue during the call or until it is started again. Until
    /// [`start_rx`](Self::start_rx), no raw row starts, sets up or reconfigures a receive queue
    /// of the port, or the port: not `rte_eth_dev_rx_queue_start`, `rte_eth_rx_queue_setup`,
    /// `rte_eth_dev_start`, `rte_eth_dev_stop`, `rte_eth_dev_reset` or `rte_eth_dev_configure`.
    pub unsafe fn stop_rx<T>(&self, lib: &Bound<W, T>, queue: u16) -> io::Result<Ended>
    where
        T: Binds<rte_eth_dev_rx_queue_stop>,
    {
        // SAFETY: the port is started and this value's (it holds a count); no burst runs on
        // the queue, by this function's contract.
        stopped(unsafe { lib.rte_eth_dev_rx_queue_stop(self.id(), queue) })
    }

    /// Starts receive queue `queue` again after [`stop_rx`](Self::stop_rx): the driver fills
    /// its ring from its pool.
    ///
    /// # Errors
    ///
    /// The driver's refusal: `ENOMEM` for a pool with too few packets, `EIO` for a removed
    /// device, `ENOTSUP`, `EINVAL`.
    ///
    /// # Safety
    ///
    /// No burst runs on the queue during the call.
    pub unsafe fn start_rx<T>(&self, lib: &Bound<W, T>, queue: u16) -> io::Result<()>
    where
        T: Binds<rte_eth_dev_rx_queue_start>,
    {
        // SAFETY: as `stop_rx`'s.
        let code = unsafe { lib.rte_eth_dev_rx_queue_start(self.id(), queue) };
        if code == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(code.saturating_neg()))
        }
    }

    /// The port's number, for the bursts.
    #[must_use]
    pub fn id(&self) -> u16 {
        self.counted.id
    }

    /// What the port says it can do (`rte_eth_dev_info_get`).
    ///
    /// # Errors
    ///
    /// `EPERM` in a process that did not start the port, no call made; the library's
    /// refusal.
    pub fn facts<T>(&self, lib: &Bound<W, T>) -> io::Result<PortFacts>
    where
        T: Binds<rte_eth_dev_info_get>,
    {
        if Creator::over(lib.world(), [self.creator()]).is_none() {
            return Err(io::Error::from_raw_os_error(EPERM.get()));
        }
        let mut info = abi::rte_eth_dev_info::default();
        // SAFETY: the port is started (this value holds it) and `info` is valid for the write.
        let answer = unsafe { lib.rte_eth_dev_info_get(self.id(), &raw mut info) };
        if answer != 0 {
            return Err(io::Error::from_raw_os_error(answer.saturating_neg()));
        }
        let split = info.rx_seg_capa.bits;
        let buffer_split = info.rx_offload_capa & BUFFER_SPLIT != 0;
        Ok(PortFacts {
            buffer_split,
            split_segments: if buffer_split {
                info.rx_seg_capa.max_nseg
            } else {
                0
            },
            split_multi_pools: buffer_split && split & 1 != 0,
            split_offset_allowed: buffer_split && split & 2 != 0,
            split_offset_align_log2: if buffer_split { (split >> 2) & 0xf } else { 0 },
            max_rx_queues: info.max_rx_queues,
            max_tx_queues: info.max_tx_queues,
            min_rx_bufsize: info.min_rx_bufsize,
            max_rx_pktlen: info.max_rx_pktlen,
            rx_offloads: info.rx_offload_capa,
        })
    }

    /// The pools of the receive queues, in queue order: a split queue's two, first then rest.
    #[must_use]
    pub fn pools(&self) -> &[Mempool<W>] {
        &self.counted.pools
    }

    /// The environment the port is in.
    #[must_use]
    pub fn eal(&self) -> &Eal<W> {
        &self.counted.eal
    }

    /// How many counts are held: this one and its clones.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.counted.counts()
    }

    /// The process that made it: the one whose last count undoes it, and the one that may
    /// make anything over it.
    #[must_use]
    pub fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// Stops and closes the port now, if this is its last count.
    ///
    /// # Errors
    ///
    /// [`CloseError::Kept`], the port back and still started: another count is held
    /// ([`NotEnded::Shared`]), this is a forked child ([`NotEnded::Forked`]), or the driver's
    /// stop failed ([`NotEnded::Refused`]). [`CloseError::Released`]: the driver's close
    /// failed, and the port is released all the same (DPDK releases it whatever the driver
    /// answered), so nothing comes back.
    #[track_caller]
    pub fn close(self) -> Result<(), CloseError<Self>> {
        let mut released = None;
        self.counted
            .end(|port| {
                // SAFETY: the last count, so no burst runs on the port; this process started
                // it.
                let code = unsafe { port.stop.rte_eth_dev_stop(port.id) };
                if code < 0 {
                    return Err(io::Error::from_raw_os_error(-code));
                }
                // SAFETY: the port is stopped and its number is not used again.
                let code = unsafe { port.close.rte_eth_dev_close(port.id) };
                port.eal.release_port(port.id);
                if code < 0 {
                    released = Some(io::Error::from_raw_os_error(-code));
                }
                Ok(())
            })
            .map_err(|(counted, why)| {
                CloseError::Kept(DestroyError {
                    owner: Self { counted },
                    source: match why {
                        EndRefusal::Shared => NotEnded::Shared,
                        EndRefusal::Forked => NotEnded::Forked,
                        EndRefusal::Failed(e) => NotEnded::Refused(e),
                    },
                })
            })?;
        released.map_or(Ok(()), |e| Err(CloseError::Released(e)))
    }
}

impl<W: World> Clone for Port<W> {
    /// Adds a count.
    fn clone(&self) -> Self {
        Self {
            counted: self.counted.clone(),
        }
    }
}

impl<W: World> fmt::Debug for Port<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Port")
            .field("id", &self.id())
            .field("queues", &self.pools().len())
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

/// `SOCKET_ID_ANY` (-1, as the unsigned the setup calls take) for `None`.
fn node(node: Option<u32>) -> c_uint {
    node.unwrap_or(c_uint::MAX)
}

/// A creation refused with `code`, an errno.
fn refused<S>(entry: &'static str, spec: S, code: c_int) -> CreateError<S> {
    CreateError {
        entry,
        spec,
        source: io::Error::from_raw_os_error(code),
    }
}

/// Whose word a queue's stop is, from what `rte_eth_dev_rx_queue_stop` answered.
fn stopped(code: c_int) -> io::Result<Ended> {
    match code {
        0 => Ok(Ended::DestroyAcked),
        code if code == -EIO.get() => Ok(Ended::Synthesized),
        code => Err(io::Error::from_raw_os_error(code.saturating_neg())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_says_whose_word_it_is() {
        assert_eq!(stopped(0).ok(), Some(Ended::DestroyAcked));
        assert_eq!(stopped(-EIO.get()).ok(), Some(Ended::Synthesized));
        let refused = stopped(-95).expect_err("no per-queue stop");
        assert_eq!(refused.raw_os_error(), Some(95));
    }
}
