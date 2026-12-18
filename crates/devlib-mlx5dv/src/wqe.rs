//! One request, built by value: [`Wqe`].

use core::ffi::c_uint;

use crate::abi::{mlx5_opcode, mlx5_wqe_ctrl};
use crate::region::{Local, Remote};

/// What a request carries or names on this side.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Body<'d> {
    /// No segment: a request of no bytes.
    Empty,
    /// Registered memory.
    Registered(Local<'d>),
    /// Bytes copied into the request.
    Inline(&'d [u8]),
}

/// One request for a send queue (the card's work queue entry), posted by
/// [`Sq::post`](crate::Sq::post).
///
/// Whether it completes is the request's own: a completion is written for one made
/// [`signalled`](Self::signalled), for every read and atomic, and for every request that fails
/// or comes after a failure. The pair's `sq_sig_all` makes no request here complete. It only
/// lets the card put a small answer into the completion
/// ([`Cqe::inline_data`](crate::Cqe::inline_data)); a read or an atomic without a completion
/// would then fail the pair, so none is made without.
///
/// The lifetime is that of the bytes it copies and of the registration its [`Local`] is of.
#[derive(Clone, Copy, Debug)]
pub struct Wqe<'d> {
    pub(crate) opcode: mlx5_opcode,
    pub(crate) flags: c_uint,
    pub(crate) body: Body<'d>,
    pub(crate) remote: Option<Remote>,
    /// What an atomic adds or stores, and what it compares.
    pub(crate) operands: Option<(u64, u64)>,
    pub(crate) imm: u32,
}

impl<'d> Wqe<'d> {
    #[inline(always)]
    const fn new(opcode: mlx5_opcode, body: Body<'d>, remote: Option<Remote>) -> Self {
        Self {
            opcode,
            flags: 0,
            body,
            remote,
            operands: None,
            imm: 0,
        }
    }

    #[inline(always)]
    const fn copied(data: &'d [u8]) -> Body<'d> {
        if data.is_empty() {
            Body::Empty
        } else {
            Body::Inline(data)
        }
    }

    #[inline(always)]
    const fn with_imm(mut self, imm: u32) -> Self {
        self.imm = imm;
        self
    }

    #[inline(always)]
    const fn with_operands(mut self, stored: u64, compared: u64) -> Self {
        self.operands = Some((stored, compared));
        self.signalled()
    }

    /// Sends `local` into a receive of the peer's.
    #[inline]
    #[must_use]
    pub const fn send(local: Local<'d>) -> Self {
        Self::new(mlx5_opcode::SEND, Body::Registered(local), None)
    }

    /// Sends `local` with an immediate. The peer's verbs show it in network byte order:
    /// `u32::from_be(wc.imm_data)` is `imm`, as for every form with one.
    #[inline]
    #[must_use]
    pub const fn send_imm(local: Local<'d>, imm: u32) -> Self {
        Self::new(mlx5_opcode::SEND_IMM, Body::Registered(local), None).with_imm(imm)
    }

    /// Sends a copy of `data`, which need not be registered and is the caller's again once the
    /// post returns. At most [`Sq::max_inline`](crate::Sq::max_inline) bytes.
    #[inline]
    #[must_use]
    pub const fn send_inline(data: &'d [u8]) -> Self {
        Self::new(mlx5_opcode::SEND, Self::copied(data), None)
    }

    /// Sends a message of no bytes.
    #[inline]
    #[must_use]
    pub const fn send_empty() -> Self {
        Self::new(mlx5_opcode::SEND, Body::Empty, None)
    }

    /// Sends a message of no bytes with an immediate.
    #[inline]
    #[must_use]
    pub const fn send_imm_empty(imm: u32) -> Self {
        Self::new(mlx5_opcode::SEND_IMM, Body::Empty, None).with_imm(imm)
    }

    /// Writes `local` into the peer's memory.
    #[inline]
    #[must_use]
    pub const fn rdma_write(local: Local<'d>, remote: Remote) -> Self {
        let body = Body::Registered(local);
        Self::new(mlx5_opcode::RDMA_WRITE, body, Some(remote))
    }

    /// Writes `local` into the peer's memory, then takes a receive of the peer's for the
    /// immediate.
    #[inline]
    #[must_use]
    pub const fn rdma_write_imm(local: Local<'d>, remote: Remote, imm: u32) -> Self {
        let body = Body::Registered(local);
        Self::new(mlx5_opcode::RDMA_WRITE_IMM, body, Some(remote)).with_imm(imm)
    }

    /// Writes a copy of `data` into the peer's memory, as [`send_inline`](Self::send_inline)
    /// sends one.
    #[inline]
    #[must_use]
    pub const fn rdma_write_inline(data: &'d [u8], remote: Remote) -> Self {
        Self::new(mlx5_opcode::RDMA_WRITE, Self::copied(data), Some(remote))
    }

    /// Writes no bytes: it succeeds where the peer is there and grants `REMOTE_WRITE`.
    #[inline]
    #[must_use]
    pub const fn rdma_write_empty(remote: Remote) -> Self {
        Self::new(mlx5_opcode::RDMA_WRITE, Body::Empty, Some(remote))
    }

    /// Writes no bytes, and takes a receive of the peer's for the immediate.
    #[inline]
    #[must_use]
    pub const fn rdma_write_imm_empty(remote: Remote, imm: u32) -> Self {
        Self::new(mlx5_opcode::RDMA_WRITE_IMM, Body::Empty, Some(remote)).with_imm(imm)
    }

    /// Reads the peer's memory into `local`. Always signalled.
    #[inline]
    #[must_use]
    pub const fn rdma_read(local: Local<'d>, remote: Remote) -> Self {
        let body = Body::Registered(local);
        Self::new(mlx5_opcode::RDMA_READ, body, Some(remote)).signalled()
    }

    /// Reads no bytes. Always signalled.
    #[inline]
    #[must_use]
    pub const fn rdma_read_empty(remote: Remote) -> Self {
        Self::new(mlx5_opcode::RDMA_READ, Body::Empty, Some(remote)).signalled()
    }

    /// Adds `add` to the peer's 8 bytes; what they held lands in `old`, which is
    /// [`MsgLen::ATOMIC`](crate::MsgLen::ATOMIC) long. Always signalled.
    #[inline]
    #[must_use]
    pub const fn atomic_fa(old: Local<'d>, remote: Remote, add: u64) -> Self {
        let body = Body::Registered(old);
        Self::new(mlx5_opcode::ATOMIC_FA, body, Some(remote)).with_operands(add, 0)
    }

    /// Stores `swap` in the peer's 8 bytes if they hold `compare`; what they held lands in
    /// `old`, as for [`atomic_fa`](Self::atomic_fa). Always signalled.
    #[inline]
    #[must_use]
    pub const fn atomic_cs(old: Local<'d>, remote: Remote, compare: u64, swap: u64) -> Self {
        let body = Body::Registered(old);
        Self::new(mlx5_opcode::ATOMIC_CS, body, Some(remote)).with_operands(swap, compare)
    }

    /// Asks for a completion when it succeeds.
    #[inline]
    #[must_use]
    pub const fn signalled(mut self) -> Self {
        self.flags |= mlx5_wqe_ctrl::CQ_UPDATE.0;
        self
    }

    /// Starts only after every earlier read and atomic of the queue has completed.
    #[inline]
    #[must_use]
    pub const fn fenced(mut self) -> Self {
        self.flags |= mlx5_wqe_ctrl::FENCE.0;
        self
    }

    /// Marks the peer's receive solicited: one it can wait for alone
    /// ([`Arm::Solicited`](crate::Arm::Solicited)).
    #[inline]
    #[must_use]
    pub const fn solicited(mut self) -> Self {
        self.flags |= mlx5_wqe_ctrl::SOLICITED.0;
        self
    }
}
