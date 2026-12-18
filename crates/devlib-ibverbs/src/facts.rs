//! What a device can do, read once from `query_device_ex` ([`Facts`]), and what one of its
//! ports carries, from `ibv_query_port` ([`PortFacts`]).

use core::mem::size_of;
use std::io;

use devlib::{Binds, MayBind};
use worldports::World;

use crate::abi;
use crate::catalogue::{Bound, ibv_query_port, query_device_ex, query_port};
use crate::device::Device;
use crate::error::forked;

/// `IBV_DEVICE_MEM_WINDOW`: the device's word that it has memory windows.
const MEM_WINDOW: u32 = 1 << 17;
/// `IBV_ODP_SUPPORT`: on-demand paging at all.
const ODP: u64 = 1 << 0;
/// `IBV_ODP_SUPPORT_IMPLICIT`: on-demand paging of the whole address space.
const ODP_IMPLICIT: u64 = 1 << 1;

/// What a device can do, as `query_device_ex` answers it, with each answer read the way the
/// devices on this host were seen to mean it.
///
/// **Windows are answered from `max_mw`, never from the capability bit.** The E810's irdma
/// sets `IBV_DEVICE_MEM_WINDOW` and answers `max_mw` 0; an allocation there fails. So
/// [`windows`](Self::windows) is `max_mw > 0`, and the bit is kept apart
/// ([`window_bit`](Self::window_bit)) only to be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    /// How many memory windows the device has: 0 is none, whatever the bit says.
    pub max_mw: u32,
    /// The capability bit `IBV_DEVICE_MEM_WINDOW`, as set: not to decide by.
    pub window_bit: bool,
    /// The most device memory one allocation may have ([`Dm`](crate::Dm)), in bytes; 0 is
    /// none.
    pub max_dm_size: u64,
    /// On-demand paging is offered.
    pub odp: bool,
    /// Implicit on-demand paging (the whole address space) is offered. This crate registers
    /// no implicit region.
    pub odp_implicit: bool,
    /// Which operations may fault over a reliable connection: `ibv_odp_transport_cap_bits`
    /// (send, receive, write, read, atomic, SRQ receive).
    pub rc_odp_caps: u32,
    /// Whose device it is, by its vendor number: what decides the behaviours this crate saw
    /// differ between providers.
    pub provider: Provider,
    /// The vendor's part number.
    pub part: u32,
    /// The largest region one registration may cover, in bytes.
    pub max_mr_size: u64,
}

/// Whose verbs provider drives a device, read from the device's vendor number: the providers
/// this crate was run on, and the rest by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    /// NVIDIA (Mellanox), vendor 0x02c9: `mlx5`, the ConnectX family.
    Mlx5,
    /// Intel, vendor 0x8086: `irdma`, the E810 and X722.
    Irdma,
    /// Another vendor, by its IEEE number.
    Other(u32),
}

impl Provider {
    /// The provider by a device's vendor number.
    #[must_use]
    pub const fn of_vendor(vendor_id: u32) -> Self {
        match vendor_id {
            0x02c9 => Self::Mlx5,
            0x8086 => Self::Irdma,
            other => Self::Other(other),
        }
    }
}

/// What one port of a device carries, as `ibv_query_port` answers it: what a transfer's sizes
/// are bounded by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortFacts {
    /// The largest payload of one packet in use, in bytes (`active_mtu`); 0 where the port
    /// answered no size.
    pub mtu: u32,
    /// The largest payload of one packet the port could use, in bytes (`max_mtu`).
    pub max_mtu: u32,
    /// The longest message one work request may carry, in bytes (`max_msg_sz`).
    pub max_message: u32,
    /// The link layer.
    pub link: LinkLayer,
    /// The port's logical state is `ACTIVE`.
    pub active: bool,
}

/// A port's link layer (`IBV_LINK_LAYER_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkLayer {
    /// InfiniBand.
    InfiniBand,
    /// Ethernet: RoCE or iWARP.
    Ethernet,
    /// Not said (0), or a value this crate does not know.
    Unspecified(u8),
}

/// The bytes an `ibv_mtu` stands for; 0 for none.
const fn mtu_bytes(mtu: abi::ibv_mtu) -> u32 {
    match mtu.0 {
        1..=5 => 128 << mtu.0,
        _ => 0,
    }
}

impl PortFacts {
    /// Reads port `port` of `device` (`ibv_query_port`, numbered from 1).
    ///
    /// # Errors
    ///
    /// `EPERM` in a forked child, where no call is made; the provider's failure: `EINVAL` for
    /// a port the device has not, `EIO`.
    ///
    /// # Safety
    ///
    /// `ops` was read for `device`'s context.
    pub unsafe fn of<W: World, L>(
        ops: &Bound<W, L>,
        device: &Device<W>,
        port: u8,
    ) -> io::Result<Self>
    where
        L: Binds<ibv_query_port> + MayBind<query_port>,
    {
        if !device.creator().has_current_pid(ops.world()) {
            return Err(forked());
        }
        let mut attr = abi::ibv_port_attr::default();
        // SAFETY: the context is open (`device` holds it) and the table's, by this function's
        // contract; `attr` is valid for the write.
        let code = unsafe { ops.port_attr(device.context().as_ptr(), port, &raw mut attr) };
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code));
        }
        Ok(Self::from_attr(&attr))
    }

    /// The facts in what `ibv_query_port` answered.
    #[must_use]
    pub const fn from_attr(attr: &abi::ibv_port_attr) -> Self {
        Self {
            mtu: mtu_bytes(attr.active_mtu),
            max_mtu: mtu_bytes(attr.max_mtu),
            max_message: attr.max_msg_sz,
            link: match attr.link_layer {
                1 => LinkLayer::InfiniBand,
                2 => LinkLayer::Ethernet,
                other => LinkLayer::Unspecified(other),
            },
            active: attr.state.0 == abi::ibv_port_state::ACTIVE.0,
        }
    }

    /// How many packets a message of `len` bytes is cut into on the wire; `None` where the port
    /// answered no MTU or the message is longer than the port carries.
    #[must_use]
    pub const fn packets(&self, len: u32) -> Option<u32> {
        if self.mtu == 0 || len > self.max_message {
            return None;
        }
        Some(if len == 0 { 1 } else { len.div_ceil(self.mtu) })
    }
}

impl Facts {
    /// Reads `device`'s facts.
    ///
    /// # Errors
    ///
    /// The provider's failure (`EOPNOTSUPP`, `EIO`).
    ///
    /// # Safety
    ///
    /// `ops` was read for `device`'s context.
    pub unsafe fn of<W: World, L>(ops: &Bound<W, L>, device: &Device<W>) -> io::Result<Self>
    where
        L: Binds<query_device_ex>,
    {
        let mut attr = abi::ibv_device_attr_ex::default();
        let size = size_of::<abi::ibv_device_attr_ex>();
        // SAFETY: the context is open (`device` holds it) and the table's, by this function's
        // contract; the input is null and `attr` is valid for `size` bytes.
        let code = unsafe {
            ops.query_device_ex(
                device.context().as_ptr(),
                core::ptr::null(),
                &raw mut attr,
                size,
            )
        };
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code));
        }
        Ok(Self::from_attr(&attr))
    }

    /// The facts in what `query_device_ex` answered.
    #[must_use]
    pub fn from_attr(attr: &abi::ibv_device_attr_ex) -> Self {
        let general = attr.odp_caps.general_caps;
        Self {
            max_mw: u32::try_from(attr.orig_attr.max_mw).unwrap_or(0),
            window_bit: attr.orig_attr.device_cap_flags & MEM_WINDOW != 0,
            max_dm_size: attr.max_dm_size,
            odp: general & ODP != 0,
            odp_implicit: general & ODP_IMPLICIT != 0,
            rc_odp_caps: attr.odp_caps.per_transport_caps.rc_odp_caps,
            provider: Provider::of_vendor(attr.orig_attr.vendor_id),
            part: attr.orig_attr.vendor_part_id,
            max_mr_size: attr.orig_attr.max_mr_size,
        }
    }

    /// Whether the device has memory windows: `max_mw` is not 0.
    #[must_use]
    pub const fn windows(&self) -> bool {
        self.max_mw > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_answered_from_max_mw_not_the_bit() {
        let mut attr = abi::ibv_device_attr_ex::default();
        attr.orig_attr.device_cap_flags = MEM_WINDOW;
        attr.orig_attr.max_mw = 0;
        let e810 = Facts::from_attr(&attr);
        assert!(e810.window_bit && !e810.windows());
        attr.orig_attr.max_mw = 16_777_216;
        assert!(Facts::from_attr(&attr).windows());
        attr.orig_attr.max_mw = -1;
        assert!(!Facts::from_attr(&attr).windows());
    }

    #[test]
    fn a_port_answers_its_sizes_in_bytes() {
        let attr = abi::ibv_port_attr {
            state: abi::ibv_port_state::ACTIVE,
            max_mtu: abi::ibv_mtu::MTU_4096,
            active_mtu: abi::ibv_mtu::MTU_1024,
            max_msg_sz: 1 << 30,
            link_layer: 2,
            ..Default::default()
        };
        let port = PortFacts::from_attr(&attr);
        assert_eq!(
            (port.mtu, port.max_mtu, port.link),
            (1024, 4096, LinkLayer::Ethernet)
        );
        assert!(port.active);
        assert_eq!(port.packets(0), Some(1));
        assert_eq!(port.packets(1025), Some(2));
        assert_eq!(port.packets((1 << 30) + 1), None);
        let unsaid = PortFacts::from_attr(&abi::ibv_port_attr::default());
        assert_eq!((unsaid.mtu, unsaid.packets(1)), (0, None));
        assert_eq!(Provider::of_vendor(0x02c9), Provider::Mlx5);
        assert_eq!(Provider::of_vendor(0x1077), Provider::Other(0x1077));
    }
}
