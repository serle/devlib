//! A completion record with whose word it is: [`Completion`].

use core::fmt;

use devlib::lease::Ended;

use crate::abi;

/// One completion of a [`Completions`](crate::Completions): the record the device wrote, or
/// one the value made, and whose word ended the request.
///
/// | Origin | Record |
/// |---|---|
/// | [`Ended::Device`] | read from the queue, any status but `WR_FLUSH_ERR` |
/// | [`Ended::Flushed`] | read from the queue, `WR_FLUSH_ERR`: the pair went to the error state and the request ended without a successful completion; a receive may hold bytes the card already placed, and a send or write may have reached the far end. A pair broken by an error completion flushes the rest after it; one moved to the error state otherwise (by the program, or a fatal async event) shows only flushes |
/// | [`Ended::DestroyAcked`] | made by [`destroy`](crate::Completions::destroy) or [`sweep`](crate::Completions::sweep): the pair's destroy returned after the device's command, the word for every request posted on it (status `WR_FLUSH_ERR`, `qp_num` the pair's) |
///
/// libibverbs synthesizes nothing on the queue, so no record is [`Ended::Synthesized`]. The
/// exceptions to a destroy's word, a receive on a shared receive queue and a window bind, are
/// not swept: neither is posted through a pair's lease here.
#[derive(Clone, Copy)]
pub struct Completion {
    /// The record.
    pub wc: abi::ibv_wc,
    /// Whose word it is.
    pub ended: Ended,
}

impl Completion {
    /// A record read from the queue, with the origin its status says.
    #[must_use]
    pub fn read(wc: abi::ibv_wc) -> Self {
        let ended = if wc.status == abi::ibv_wc_status::WR_FLUSH_ERR {
            Ended::Flushed
        } else {
            Ended::Device
        };
        Self { wc, ended }
    }

    /// The window key a peer's `SEND_WITH_INV` invalidated, for a receive that ended by one:
    /// what was bound under it is out of every peer's reach.
    #[must_use]
    pub fn invalidated(&self) -> Option<u32> {
        let with = self.wc.wc_flags & abi::ibv_wc_flags::WITH_INV.bits() != 0;
        (self.wc.status == abi::ibv_wc_status::SUCCESS && with).then_some(self.wc.imm_data)
    }
}

impl fmt::Debug for Completion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Completion")
            .field("wr_id", &self.wc.wr_id)
            .field("status", &self.wc.status)
            .field("qp_num", &self.wc.qp_num)
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use devlib::lease::Ended;

    use super::Completion;
    use crate::abi;

    #[test]
    fn a_flush_is_flushed_and_every_other_status_the_devices() {
        let of = |status| {
            Completion::read(abi::ibv_wc {
                status,
                ..Default::default()
            })
            .ended
        };
        assert_eq!(of(abi::ibv_wc_status::WR_FLUSH_ERR), Ended::Flushed);
        assert_eq!(of(abi::ibv_wc_status::SUCCESS), Ended::Device);
        assert_eq!(of(abi::ibv_wc_status::LOC_PROT_ERR), Ended::Device);
    }

    #[test]
    fn a_key_is_invalidated_only_by_a_receive_that_succeeded_and_says_so() {
        let of = |status, wc_flags| {
            Completion::read(abi::ibv_wc {
                status,
                wc_flags,
                imm_data: 0x1234_5607,
                ..Default::default()
            })
            .invalidated()
        };
        let (ok, with) = (
            abi::ibv_wc_status::SUCCESS,
            abi::ibv_wc_flags::WITH_INV.bits(),
        );
        assert_eq!(of(ok, with), Some(0x1234_5607));
        assert_eq!(of(ok, 0), None, "an immediate word is no key");
        assert_eq!(of(abi::ibv_wc_status::WR_FLUSH_ERR, with), None);
    }
}
