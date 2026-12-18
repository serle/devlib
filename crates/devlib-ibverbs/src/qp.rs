//! A queue pair, owned: [`Qp`], declared by a [`QpSpec`].
//!
//! A queue pair is one end of a connection: requests posted to its send queue go to the peer,
//! and requests posted to its receive queue say where the peer's messages land. Each ends as a
//! completion in the completion queue the pair was created with.

use core::ffi::{c_int, c_void};
use core::fmt;
use core::ptr::{self, NonNull};
use std::io;

use devlib::{Binds, Counted, Creator, One, Undo, Undone};
use worldports::{Call, World};

use crate::abi;
use crate::catalogue::{Bound, ibv_create_qp, ibv_destroy_qp};
use crate::cq::Cq;
use crate::device::Pd;
use crate::error::{CreateError, DestroyError, ended, forked, invalid};
use crate::srq::Srq;

/// What a queue pair is created with.
pub struct QpSpec<'a, W: World> {
    /// The protection domain.
    pub pd: &'a Pd<W>,
    /// Where its send completions arrive.
    pub send_cq: &'a Cq<W>,
    /// Where its receive completions arrive; it may be the same queue.
    pub recv_cq: &'a Cq<W>,
    /// The shared receive queue it takes from, if any.
    pub srq: Option<&'a Srq<W>>,
    /// The fewest requests and pieces each queue must hold; the library may grant more.
    pub cap: abi::ibv_qp_cap,
    /// Its transport.
    pub qp_type: abi::ibv_qp_type,
    /// Whether every send request's completion is reported, and not only those asked for
    /// with `ibv_send_flags::SIGNALED`.
    pub sq_sig_all: bool,
    /// A word of the caller's, kept in the queue pair.
    pub qp_context: *mut c_void,
}

impl<W: World> Clone for QpSpec<'_, W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W: World> Copy for QpSpec<'_, W> {}

impl<W: World> fmt::Debug for QpSpec<'_, W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QpSpec")
            .field("pd", &self.pd)
            .field("send_cq", &self.send_cq)
            .field("recv_cq", &self.recv_cq)
            .field("srq", &self.srq)
            .field("qp_type", &self.qp_type)
            .field("sq_sig_all", &self.sq_sig_all)
            .finish_non_exhaustive()
    }
}

/// The pair a [`Qp`] owns, with the counts it holds of its parents.
struct Created<W: World> {
    raw: NonNull<abi::ibv_qp>,
    lib: Bound<W, One<ibv_destroy_qp>>,
    qp_num: u32,
    qp_type: abi::ibv_qp_type,
    cap: abi::ibv_qp_cap,
    pd: Pd<W>,
    send_cq: Cq<W>,
    recv_cq: Cq<W>,
    srq: Option<Srq<W>>,
}

// SAFETY: the library's objects may be used from any thread; `Created` is reached only through
// its `Counted`, which has one count (a `Qp` is not `Clone`) and undoes it once.
unsafe impl<W: World> Send for Created<W> {}
// SAFETY: as above.
unsafe impl<W: World> Sync for Created<W> {}

impl<W: World> Undo for Created<W> {
    const WHAT: &str = "ibv_qp";
    type World = W;
    fn world(&self) -> &W {
        self.lib.world()
    }
    fn undo(&mut self) -> Undone {
        // SAFETY: the pair is live, and its one owner is going.
        let code = unsafe { self.lib.always().ibv_destroy_qp(self.raw.as_ptr()) };
        Undone::by_code(code)
    }
}

/// A queue pair, owned: destroyed when dropped.
///
/// It is created in the reset state. A reliable-connection pair is moved to a state that
/// carries traffic by [`connect`](Self::connect); any other move is the caller's, with
/// `ibv_modify_qp` on [`as_ptr`](Self::as_ptr).
///
/// - Neither `Copy` nor `Clone`: one value, one queue pair. It holds a count of its domain,
///   its completion queues and its shared receive queue, so none of them goes first.
/// - Refused before the library is called, `EINVAL` with the spec back in the error: a
///   completion queue, or a shared receive queue, of another device than the domain's. (The
///   library passes the kernel the queue's number, which the kernel looks up among the
///   domain's device's own: unrefused, the pair would be attached to whichever of that
///   device's queues has the number.)
/// - Destroying drops the requests still posted, with no completion: memory they name may be
///   deregistered only afterwards. The destroy returns after the device's firmware command,
///   so it is the device's word for the pair's own requests; it is no word for receives on a
///   shared receive queue, nor for a window bind.
/// - The drop's call is told to the world and always made: a test can refuse
///   [`destroy`](Self::destroy), never a drop. If the drop's call fails, the pair is leaked.
///   In a process that did not create it a drop calls nothing.
pub struct Qp<W: World> {
    counted: Counted<Created<W>>,
}

impl<W: World> Qp<W> {
    /// Creates a queue pair in `spec.pd`, in the reset state.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a spec refused before the call; otherwise the library's own failure. The
    /// spec comes back in the error.
    #[track_caller]
    pub fn new<'a, T>(
        lib: &Bound<W, T>,
        spec: QpSpec<'a, W>,
    ) -> Result<Self, CreateError<QpSpec<'a, W>>>
    where
        T: Binds<ibv_create_qp> + Binds<ibv_destroy_qp>,
    {
        let entry = ibv_create_qp::ENTRY;
        let context = spec.pd.device().context();
        let of_domain = |cq: &Cq<W>| cq.context() == context;
        let srq_of_domain = spec
            .srq
            .is_none_or(|srq| srq.pd().device().context() == context);
        if !of_domain(spec.send_cq) || !of_domain(spec.recv_cq) || !srq_of_domain {
            return Err(CreateError {
                entry,
                spec,
                source: invalid(),
            });
        }
        let pd = spec.pd.creator();
        let parents = [
            pd,
            spec.send_cq.creator(),
            spec.recv_cq.creator(),
            spec.srq.map_or(pd, Srq::creator),
        ];
        let Some(creator) = Creator::over(lib.world(), parents) else {
            return Err(CreateError {
                entry,
                spec,
                source: forked(),
            });
        };
        let mut attr = abi::ibv_qp_init_attr {
            qp_context: spec.qp_context,
            send_cq: spec.send_cq.as_ptr(),
            recv_cq: spec.recv_cq.as_ptr(),
            srq: spec.srq.map_or(ptr::null_mut(), Srq::as_ptr),
            cap: spec.cap,
            qp_type: spec.qp_type,
            sq_sig_all: c_int::from(spec.sq_sig_all),
        };
        // SAFETY: the domain and every queue named are live (the spec borrows a count of
        // each) and of one device; `attr` is valid for reads and writes during the call.
        let made = unsafe { lib.ibv_create_qp(spec.pd.as_non_null().as_ptr(), &raw mut attr) };
        let Some(raw) = NonNull::new(made) else {
            return Err(CreateError {
                entry,
                spec,
                source: io::Error::last_os_error(),
            });
        };
        // SAFETY: the library answered a live pair; the projection stays inside it.
        let qp_num = unsafe { &raw const (*raw.as_ptr()).qp_num };
        // SAFETY: as above; the library wrote the field before it answered.
        let qp_num = unsafe { qp_num.read() };
        Ok(Self {
            counted: Counted::with_creator(
                Created {
                    raw,
                    lib: lib.only::<ibv_destroy_qp>(),
                    qp_num,
                    qp_type: spec.qp_type,
                    cap: attr.cap,
                    pd: spec.pd.clone(),
                    send_cq: spec.send_cq.clone(),
                    recv_cq: spec.recv_cq.clone(),
                    srq: spec.srq.cloned(),
                },
                creator,
            ),
        })
    }

    /// The process that created the pair.
    pub(crate) fn creator(&self) -> Creator {
        self.counted.creator()
    }

    /// The world the pair's calls are made in.
    pub(crate) fn world(&self) -> &W {
        self.counted.lib.world()
    }

    /// Destroys the queue pair now.
    ///
    /// # Errors
    ///
    /// `EPERM` in a process that did not create it, where no call is made, or the library's
    /// failure. The pair comes back in the error, for destroying again.
    #[track_caller]
    pub fn destroy(self) -> Result<(), DestroyError<Self>> {
        let entry = ibv_destroy_qp::ENTRY;
        self.counted
            .end(|pair| {
                // SAFETY: the pair is live and this is its one owner; on success it is not used
                // again.
                let code = unsafe { pair.lib.ibv_destroy_qp(pair.raw.as_ptr()) };
                if code == 0 {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(code))
                }
            })
            .map_err(|(counted, why)| ended(entry, Self { counted }, why))
    }

    /// The raw `ibv_qp`, never null, for the calls not wrapped here (`ibv_modify_qp`,
    /// `ibv_query_qp`, `post_send`, `post_recv`). Never pass it to `ibv_destroy_qp`: drop the
    /// pair instead.
    #[must_use]
    pub fn as_ptr(&self) -> *mut abi::ibv_qp {
        self.counted.raw.as_ptr()
    }

    /// The protection domain it was created in.
    #[must_use]
    pub fn pd(&self) -> &Pd<W> {
        &self.counted.pd
    }

    /// Where its send completions arrive.
    #[must_use]
    pub fn send_cq(&self) -> &Cq<W> {
        &self.counted.send_cq
    }

    /// Where its receive completions arrive.
    #[must_use]
    pub fn recv_cq(&self) -> &Cq<W> {
        &self.counted.recv_cq
    }

    /// The shared receive queue it takes from, if any.
    #[must_use]
    pub fn srq(&self) -> Option<&Srq<W>> {
        self.counted.srq.as_ref()
    }

    /// The number a peer names the pair by.
    #[must_use]
    pub fn qp_num(&self) -> u32 {
        self.counted.qp_num
    }

    /// Its transport.
    #[must_use]
    pub fn qp_type(&self) -> abi::ibv_qp_type {
        self.counted.qp_type
    }

    /// What the library granted at creation: at least what was asked for.
    #[must_use]
    pub fn cap(&self) -> abi::ibv_qp_cap {
        self.counted.cap
    }
}

impl<W: World> fmt::Debug for Qp<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Qp")
            .field("raw", &self.counted.raw)
            .field("qp_num", &self.counted.qp_num)
            .finish_non_exhaustive()
    }
}
