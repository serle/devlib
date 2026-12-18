//! The kept duplicate (`devlib::handover`), with this crate's refusal.

use std::io::ErrorKind;

use worldports::{AsDescriptor, FdOf, IntoOwnedFd, ShareFds};

pub(crate) use devlib::handover::GivenUp;
use devlib::handover::Refused;

use crate::error::Refusal;

/// [`devlib::handover::give_up`], its refusal as this crate's.
pub(crate) fn give_up<W, D>(w: &W, fd: D) -> Result<GivenUp<FdOf<W>>, (D, Refusal)>
where
    W: ShareFds,
    D: AsDescriptor<W::Os> + IntoOwnedFd,
{
    devlib::handover::give_up(w, fd).map_err(|(fd, e)| {
        let why = match e {
            Refused::Reserve => Refusal::DescriptorReserve,
            Refused::Limit { soft } => Refusal::DescriptorLimit { soft },
            Refused::Os(e) => Refusal::Unadopted(e.kind()),
            Refused::Forked => Refusal::Forked,
            _ => Refusal::Unadopted(ErrorKind::Unsupported),
        };
        (fd, why)
    })
}
