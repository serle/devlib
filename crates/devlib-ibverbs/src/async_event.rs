//! What a device reports outside its completion queues: [`AsyncEvent`], read by
//! [`Device::next_async_event`](crate::Device::next_async_event).

use core::ffi::{c_int, c_void};

use crate::abi::{self, ibv_event_type as Kind};

/// One asynchronous event of a device, acknowledged already.
///
/// ```no_run
/// use devlib_ibverbs::{AsyncEvent, Concerns, Device, Qp, abi::ibv_event_type};
///
/// # #[devlib::table(library = devlib_ibverbs::Ibverbs)]
/// # struct Events { ibv_get_async_event: _, ibv_ack_async_event: _ }
/// # fn watch<W: worldports::World>(
/// #     lib: &devlib_ibverbs::Bound<W, &'static Events>, device: &Device<W>, qp: &Qp<W>,
/// # ) -> std::io::Result<()> {
/// // Poll or park on `device.async_fd()`, then take what waits.
/// while let Some(event) = device.next_async_event(lib)? {
///     match event {
///         AsyncEvent { concerns: Concerns::Qp(of), .. } if of == qp.as_ptr() => {
///             println!("our pair: {:?}", event.kind);
///         }
///         AsyncEvent { kind: ibv_event_type::DEVICE_FATAL, .. } => break,
///         other => println!("{other:?}"),
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AsyncEvent {
    /// What happened, as the device's driver reported it: a value newer than this crate's names
    /// is passed through.
    pub kind: abi::ibv_event_type,
    /// What it happened to.
    pub concerns: Concerns,
}

/// What an [`AsyncEvent`] is about.
///
/// An object is named by its address, to compare with an owner's `as_ptr`: the event is
/// acknowledged, so the object may have been destroyed since, and the address be another's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Concerns {
    /// A completion queue.
    Cq(*mut abi::ibv_cq),
    /// A queue pair.
    Qp(*mut abi::ibv_qp),
    /// A shared receive queue.
    Srq(*mut abi::ibv_srq),
    /// A work queue.
    Wq(*mut c_void),
    /// A port, from 1.
    Port(c_int),
    /// The whole device.
    Device,
    /// An event this crate does not know, with the number that came with it (a port's, for the
    /// kinds the library itself does not know).
    Unknown(c_int),
}

impl AsyncEvent {
    /// The event the library stored.
    ///
    /// # Safety
    ///
    /// `event` was stored by `ibv_get_async_event`, which writes the member of `element` its
    /// type selects.
    pub(crate) unsafe fn read(event: &abi::ibv_async_event) -> Self {
        let element = &event.element;
        let concerns = match event.event_type {
            // SAFETY: the library stored the queue for this type.
            Kind::CQ_ERR => Concerns::Cq(unsafe { element.cq }),
            Kind::QP_FATAL
            | Kind::QP_REQ_ERR
            | Kind::QP_ACCESS_ERR
            | Kind::COMM_EST
            | Kind::SQ_DRAINED
            | Kind::PATH_MIG
            | Kind::PATH_MIG_ERR
            | Kind::QP_LAST_WQE_REACHED => {
                // SAFETY: the library stored the pair for these types.
                Concerns::Qp(unsafe { element.qp })
            }
            Kind::SRQ_ERR | Kind::SRQ_LIMIT_REACHED => {
                // SAFETY: the library stored the shared receive queue for these types.
                Concerns::Srq(unsafe { element.srq })
            }
            // SAFETY: the library stored the work queue for this type.
            Kind::WQ_FATAL => Concerns::Wq(unsafe { element.wq }),
            Kind::DEVICE_FATAL => Concerns::Device,
            Kind::PORT_ACTIVE
            | Kind::PORT_ERR
            | Kind::LID_CHANGE
            | Kind::PKEY_CHANGE
            | Kind::SM_CHANGE
            | Kind::CLIENT_REREGISTER
            | Kind::GID_CHANGE => {
                // SAFETY: the library stored the port for these types.
                Concerns::Port(unsafe { element.port_num })
            }
            // SAFETY: the library stores a number for every type it does not name.
            _ => Concerns::Unknown(unsafe { element.port_num }),
        };
        Self {
            kind: event.event_type,
            concerns,
        }
    }
}

#[cfg(test)]
mod tests {
    use core::ptr::without_provenance_mut;

    use super::*;

    #[test]
    fn an_event_names_what_its_type_is_about_and_an_unknown_type_passes_raw() {
        let read = |event_type, element| {
            // SAFETY: each case stores the member its type selects, as the library does.
            unsafe {
                AsyncEvent::read(&abi::ibv_async_event {
                    element,
                    event_type,
                })
            }
        };
        let qp = without_provenance_mut(0x1000);
        let fatal = read(Kind::QP_FATAL, abi::ibv_async_event_element { qp });
        assert_eq!(
            (fatal.kind, fatal.concerns),
            (Kind::QP_FATAL, Concerns::Qp(qp))
        );
        let srq = without_provenance_mut(0x2000);
        let limit = read(
            Kind::SRQ_LIMIT_REACHED,
            abi::ibv_async_event_element { srq },
        );
        assert_eq!(limit.concerns, Concerns::Srq(srq));
        let port = || abi::ibv_async_event_element { port_num: 2 };
        assert_eq!(read(Kind::PORT_ERR, port()).concerns, Concerns::Port(2));
        assert_eq!(read(Kind::DEVICE_FATAL, port()).concerns, Concerns::Device);
        let newer = read(abi::ibv_event_type(20), port());
        assert_eq!(
            (newer.kind.0, newer.concerns),
            (20, Concerns::Unknown(2)),
            "a kind with no name here"
        );
    }
}
