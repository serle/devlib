//! A reliable connection's three steps, from reset to ready to send: [`Qp::connect`], declared
//! by a [`ConnectSpec`].

use core::fmt;
use std::io;

use devlib::Binds;
use worldports::World;

use crate::abi;
use crate::abi::ibv_qp_attr_mask as mask;
use crate::catalogue::{Bound, ibv_modify_qp};
use crate::error::{forked, invalid};
use crate::qp::Qp;

/// How a reliable-connection pair is connected to its peer: where the peer is, and how the two
/// talk. The peer's three values come from the peer, over any channel; the rest is this side's.
///
/// The default is a connection on port 1 by GID index 0, with 1024-byte packets, the peer
/// allowed to read and write registrations that grant it, one read or atomic out each way,
/// and the usual timers and retries; the peer's values are zero, and are always given.
///
/// Three of the defaults keep an idle connection alive, and a spec that changes one gives
/// that up:
///
/// - `access` grants `REMOTE_WRITE`, which a write of no bytes needs too. Such a write is the
///   cheapest way to ask whether the peer is there: it takes no receive and touches no memory.
///   Without the grant an mlx5 peer refuses it, and its pair moves to the error state.
/// - `rnr_retry` 7 tries again without end while the peer has no receive posted, so a slow
///   peer is not taken for a dead one; `timeout` and `retry_cnt` find the dead one.
/// - `min_rnr_timer` 12 spaces those tries by 0.64 ms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectSpec {
    /// The port the pair sends from, counted from 1.
    pub port: u8,
    /// The partition key's index in the port's table.
    pub pkey_index: u16,
    /// The index of this port's GID the packets carry as their source: for RoCE v2, one of
    /// that type (`_ibv_query_gid_ex` says which).
    pub gid_index: u8,
    /// What the peer may do to this side's registrations, beside what each grants:
    /// `REMOTE_WRITE`, `REMOTE_READ`, `REMOTE_ATOMIC`.
    pub access: abi::ibv_access_flags,
    /// The largest packet, no larger than either port's active MTU.
    pub mtu: abi::ibv_mtu,
    /// The peer pair's number.
    pub peer_qp_num: u32,
    /// The first packet sequence number the peer sends.
    pub peer_psn: u32,
    /// The peer port's GID.
    pub peer_gid: [u8; 16],
    /// The routers a packet may cross.
    pub hop_limit: u8,
    /// The first packet sequence number this side sends: the peer's `peer_psn`.
    pub psn: u32,
    /// Reads and atomics this side has out at once.
    pub max_rd_atomic: u8,
    /// Reads and atomics the peer may have out against this side at once.
    pub max_dest_rd_atomic: u8,
    /// The wait before a send the peer was not ready for is tried again, as the code the
    /// specification tabulates (12 is 0.64 ms).
    pub min_rnr_timer: u8,
    /// The wait for an acknowledgement: 4.096 µs times 2 to this power (14 is 67 ms).
    pub timeout: u8,
    /// How often a send that timed out is tried again, at most 7.
    pub retry_cnt: u8,
    /// How often a send the peer was not ready for is tried again; 7 is without end.
    pub rnr_retry: u8,
}

impl Default for ConnectSpec {
    fn default() -> Self {
        Self {
            port: 1,
            pkey_index: 0,
            gid_index: 0,
            access: abi::ibv_access_flags::REMOTE_WRITE | abi::ibv_access_flags::REMOTE_READ,
            mtu: abi::ibv_mtu::MTU_1024,
            peer_qp_num: 0,
            peer_psn: 0,
            peer_gid: [0; 16],
            hop_limit: 64,
            psn: 0,
            max_rd_atomic: 1,
            max_dest_rd_atomic: 1,
            min_rnr_timer: 12,
            timeout: 14,
            retry_cnt: 7,
            rnr_retry: 7,
        }
    }
}

/// A connection that stopped at one of its three steps.
///
/// The pair is in the state the step before left it: reset where the first failed. It may be
/// connected again from there only after it is moved back to reset, which this crate does not
/// wrap.
#[derive(thiserror::Error)]
#[error("ibverbs.ibv_modify_qp to {step:?} failed")]
pub struct ConnectError {
    pub(crate) step: abi::ibv_qp_state,
    pub(crate) source: io::Error,
}

impl ConnectError {
    /// The state the failing step was to reach: `INIT`, `RTR` or `RTS`.
    #[must_use]
    pub fn step(&self) -> abi::ibv_qp_state {
        self.step
    }

    /// Why it failed: the library's code, `EINVAL` for a pair that is not a reliable
    /// connection, or `EPERM` in a forked child. The last two make no call.
    #[must_use]
    pub fn error(&self) -> &io::Error {
        &self.source
    }
}

impl fmt::Debug for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectError")
            .field("step", &self.step)
            .field("source", &self.source)
            .finish()
    }
}

/// Drops the step.
impl From<ConnectError> for io::Error {
    fn from(e: ConnectError) -> Self {
        e.source
    }
}

impl<W: World> Qp<W> {
    /// Connects a reliable-connection pair, from reset, to the peer `spec` names: three
    /// `ibv_modify_qp` calls, to `INIT`, to ready to receive (`RTR`) and to ready to send
    /// (`RTS`). The peer may send once this side is ready to receive; a receive posted after
    /// the first step is kept for its first message.
    ///
    /// Safe: the pair is live and this is its owner, and what the peer may then do to this
    /// side's memory is bounded by what each registration grants ([`Mr`](crate::Mr)'s
    /// access).
    ///
    /// # Errors
    ///
    /// [`ConnectError`], naming the step that failed: `EINVAL` before any call for a pair that
    /// is not `RC`, `EPERM` before any call in a forked child, or the library's own failure.
    #[track_caller]
    pub fn connect<T>(&self, lib: &Bound<W, T>, spec: &ConnectSpec) -> Result<(), ConnectError>
    where
        T: Binds<ibv_modify_qp>,
    {
        let first = abi::ibv_qp_state::INIT;
        if !self.creator().is_current(self.world()) {
            return Err(ConnectError {
                step: first,
                source: forked(),
            });
        }
        if self.qp_type() != abi::ibv_qp_type::RC {
            return Err(ConnectError {
                step: first,
                source: invalid(),
            });
        }
        let modify = |mut attr: abi::ibv_qp_attr, which: mask| {
            let step = attr.qp_state;
            // SAFETY: the pair is live and `attr` is valid for the read.
            let code = unsafe {
                lib.ibv_modify_qp(self.as_ptr(), &raw mut attr, which.bits().cast_signed())
            };
            match code {
                0 => Ok(()),
                code => Err(ConnectError {
                    step,
                    source: io::Error::from_raw_os_error(code),
                }),
            }
        };
        let init = abi::ibv_qp_attr {
            qp_state: first,
            port_num: spec.port,
            pkey_index: spec.pkey_index,
            qp_access_flags: spec.access.bits(),
            ..Default::default()
        };
        modify(
            init,
            mask::STATE | mask::PKEY_INDEX | mask::PORT | mask::ACCESS_FLAGS,
        )?;
        let rtr = abi::ibv_qp_attr {
            qp_state: abi::ibv_qp_state::RTR,
            path_mtu: spec.mtu,
            dest_qp_num: spec.peer_qp_num,
            rq_psn: spec.peer_psn,
            max_dest_rd_atomic: spec.max_dest_rd_atomic,
            min_rnr_timer: spec.min_rnr_timer,
            ah_attr: abi::ibv_ah_attr {
                grh: abi::ibv_global_route {
                    dgid: abi::ibv_gid { raw: spec.peer_gid },
                    sgid_index: spec.gid_index,
                    hop_limit: spec.hop_limit,
                    ..Default::default()
                },
                is_global: 1,
                port_num: spec.port,
                ..Default::default()
            },
            ..Default::default()
        };
        modify(
            rtr,
            mask::STATE
                | mask::AV
                | mask::PATH_MTU
                | mask::DEST_QPN
                | mask::RQ_PSN
                | mask::MAX_DEST_RD_ATOMIC
                | mask::MIN_RNR_TIMER,
        )?;
        let rts = abi::ibv_qp_attr {
            qp_state: abi::ibv_qp_state::RTS,
            sq_psn: spec.psn,
            timeout: spec.timeout,
            retry_cnt: spec.retry_cnt,
            rnr_retry: spec.rnr_retry,
            max_rd_atomic: spec.max_rd_atomic,
            ..Default::default()
        };
        modify(
            rts,
            mask::STATE
                | mask::TIMEOUT
                | mask::RETRY_CNT
                | mask::RNR_RETRY
                | mask::SQ_PSN
                | mask::MAX_QP_RD_ATOMIC,
        )
    }
}
