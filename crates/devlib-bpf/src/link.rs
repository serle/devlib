//! A program attached to an interface, owned: [`Link`], declared by a [`LinkSpec`]; and what
//! an interface has attached, [`Attached`].

use core::ffi::c_int;
use core::fmt;
use core::mem::ManuallyDrop;
use core::ptr::NonNull;

use devlib::{Binds, One};
use worldports::{Call, Os, Pid, World};

use crate::abi;
use crate::catalogue::{Bound, bpf_link__destroy, bpf_program__attach_xdp, bpf_xdp_query};
use crate::error::{CallError, CreateError, invalid, spent};
use crate::object::Program;

/// An attachment, declared: the program, and the interface it runs on.
#[derive(Clone, Copy, Debug)]
pub struct LinkSpec<'o> {
    /// The XDP program, of a loaded object.
    pub program: Program<'o>,
    /// The interface's index (`if_nametoindex`), in the calling thread's network namespace.
    pub ifindex: u32,
}

/// A program attached to an interface, owned: the program runs on every frame the interface
/// receives, and is detached when this is dropped.
///
/// | At the drop | What happens |
/// |---|---|
/// | in the process that attached it | `bpf_link__destroy`; the call is told to the world and always made. On a real port it may take as long as the attach did, a second and more |
/// | in a forked child | nothing: the child's copy of the link's descriptor keeps the program attached until the child ends, whatever the parent does |
///
/// It borrows nothing once made: the kernel keeps the program for the link, so a `Link` may
/// outlive the [`Object`](crate::Object) its program came from, and neither drop order
/// fails.
///
/// It may be sent to another thread. Neither `Copy` nor `Clone`: one value, one attachment.
pub struct Link<W: World> {
    raw: NonNull<abi::bpf_link>,
    destroy: Bound<W, One<bpf_link__destroy>>,
    made_by: Pid,
}

// SAFETY: a link is libbpf's own memory and one descriptor; nothing of it belongs to the
// thread that attached it.
unsafe impl<W: World> Send for Link<W> {}

impl<W: World> Link<W> {
    /// Attaches the program to the interface, in the mode the kernel picks: native where the
    /// driver has it. [`attached`] says which. The call returns when the program runs; on a
    /// real port that may be a second and more, and the port's carrier may drop meanwhile.
    ///
    /// # Errors
    ///
    /// libbpf's or the kernel's code, and the spec comes back in the error: `EBUSY`, the
    /// interface already has a program; `EINVAL`, no such interface, or an index no `int`
    /// holds, for which the library is not called.
    ///
    /// # Safety
    ///
    /// `ifindex` names the interface the caller means: the kernel checks only that one
    /// exists, and from the call on the program decides what that interface receives.
    #[track_caller]
    pub unsafe fn new<'o, T>(
        lib: &Bound<W, T>,
        spec: LinkSpec<'o>,
    ) -> Result<Self, CreateError<LinkSpec<'o>>>
    where
        T: Binds<bpf_program__attach_xdp> + Binds<bpf_link__destroy>,
    {
        let entry = bpf_program__attach_xdp::ENTRY;
        let Ok(ifindex) = c_int::try_from(spec.ifindex) else {
            return Err(CreateError {
                entry,
                spec,
                source: invalid(),
            });
        };
        // SAFETY: the program is live, as its object is borrowed by the spec, and the object
        // is loaded, as every `Object` is; the interface is the caller's contract.
        let raw = unsafe { lib.bpf_program__attach_xdp(spec.program.as_ptr(), ifindex) };
        let Some(raw) = NonNull::new(raw) else {
            let source = std::io::Error::last_os_error();
            return Err(CreateError {
                entry,
                spec,
                source,
            });
        };
        Ok(Self {
            raw,
            destroy: lib.only::<bpf_link__destroy>(),
            made_by: lib.world().os().getpid(),
        })
    }

    /// The raw link, never null, for the calls not wrapped here. Never pass it to
    /// `bpf_link__destroy`: drop the `Link` instead.
    #[must_use]
    pub const fn as_ptr(&self) -> *mut abi::bpf_link {
        self.raw.as_ptr()
    }

    /// Whether this process is a forked child of the one that attached the link.
    fn forked(&self) -> bool {
        self.destroy.world().os().getpid() != self.made_by
    }

    /// Detaches the program now, for a caller that wants the wait at a point it chose and
    /// not in a drop.
    ///
    /// # Errors
    ///
    /// The code of closing the link's descriptor, or `EPERM` in a forked child, where no
    /// call is made. No owner comes back: libbpf frees the link whatever it answers, and in
    /// a child there is nothing of the child's to keep.
    #[track_caller]
    pub fn detach(self) -> Result<(), CallError> {
        let entry = bpf_link__destroy::ENTRY;
        // Its own drop is given up before the call: a panic in it cannot destroy twice.
        let this = ManuallyDrop::new(self);
        let answer = if this.forked() {
            -devlib::errno::EPERM.get()
        } else {
            // SAFETY: the link is live and this is its one owner; it is not used again.
            unsafe { this.destroy.bpf_link__destroy(this.raw.as_ptr()) }
        };
        spent(this, |this| &this.destroy);
        if answer < 0 {
            return Err(CallError::negated(entry, answer));
        }
        Ok(())
    }
}

impl<W: World> Drop for Link<W> {
    fn drop(&mut self) {
        if self.forked() {
            // The parent's link.
            return;
        }
        // SAFETY: the link is live and this value owns it. It is freed whatever the call
        // answers, so there is nothing to hand to anyone.
        let _ = unsafe { self.destroy.always().bpf_link__destroy(self.raw.as_ptr()) };
    }
}

impl<W: World> fmt::Debug for Link<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link")
            .field("raw", &self.raw)
            .finish_non_exhaustive()
    }
}

/// What an interface has attached, and what its driver can do, as [`attached`] read it.
///
/// A library older than 1.2 fills no `features`, and one older than 1.3 no `zero_copy_segments`:
/// both then read 0, as they do for a driver without the ability.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attached {
    /// The id of the program the driver runs (native mode); 0 for none.
    pub driver_program: u32,
    /// The id of the program the stack runs (generic mode); 0 for none.
    pub generic_program: u32,
    /// The id of the program the card itself runs; 0 for none.
    pub hardware_program: u32,
    /// The kernel's word for the mode in use: 0 for nothing attached,
    /// [`abi::XDP_ATTACHED_DRV`], [`abi::XDP_ATTACHED_SKB`], 3 for the card, 4 for several.
    pub mode: u8,
    /// What the driver can do: the [`abi::NETDEV_XDP_ACT_BASIC`] bits.
    pub features: u64,
    /// The most chunks a zero-copy frame may span; 0 where the driver has no zero-copy.
    pub zero_copy_segments: u32,
}

impl Attached {
    /// Whether any program is attached, in any mode.
    #[must_use]
    pub const fn any(&self) -> bool {
        self.mode != 0
    }

    /// Whether the driver itself runs the program, on its own receive buffers.
    #[must_use]
    pub const fn is_native(&self) -> bool {
        self.mode == abi::XDP_ATTACHED_DRV
    }

    /// Whether the driver offers zero-copy `AF_XDP`.
    #[must_use]
    pub const fn zero_copy(&self) -> bool {
        self.features & abi::NETDEV_XDP_ACT_XSK_ZEROCOPY != 0
    }
}

/// Reads what the interface has attached and what its driver can do.
///
/// # Errors
///
/// libbpf's code: `ENODEV` for an index that names no interface, `ERANGE` for index 0, or one
/// from the netlink socket it opens for the question; `EINVAL` for an index no `int` holds, for
/// which the library is not called.
#[track_caller]
pub fn attached<W: World, T>(lib: &Bound<W, T>, ifindex: u32) -> Result<Attached, CallError>
where
    T: Binds<bpf_xdp_query>,
{
    let entry = bpf_xdp_query::ENTRY;
    let Ok(ifindex) = c_int::try_from(ifindex) else {
        return Err(CallError {
            entry,
            source: invalid(),
        });
    };
    let mut opts = abi::bpf_xdp_query_opts::sized();
    // SAFETY: the options are live for the call, with `sz` their size.
    let answer = unsafe { lib.bpf_xdp_query(ifindex, 0, &raw mut opts) };
    if answer < 0 {
        return Err(CallError::negated(entry, answer));
    }
    Ok(Attached {
        driver_program: opts.drv_prog_id,
        generic_program: opts.skb_prog_id,
        hardware_program: opts.hw_prog_id,
        mode: opts.attach_mode,
        features: opts.feature_flags,
        zero_copy_segments: opts.xdp_zc_max_segs,
    })
}
