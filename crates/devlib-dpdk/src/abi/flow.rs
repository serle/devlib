// SPDX-License-Identifier: BSD-3-Clause
// Transcribed from DPDK's `rte_flow.h`:
// Copyright 2016 6WIND S.A.
// Copyright 2016 Mellanox Technologies, Ltd

//! Flow rules: a rule's attributes, its pattern of items, its actions, and the error a
//! failed call fills in.

use core::ffi::{c_char, c_uint, c_void};

devlib::abi! {
    /// A flow rule a port holds.
    #[abi(c = "struct rte_flow", opaque)]
    pub struct rte_flow;

    /// A rule's group and priority, then `ingress`, `egress` and `transfer`, one bit each from
    /// the lowest.
    #[abi(c = "struct rte_flow_attr")]
    #[repr(C)]
    pub struct rte_flow_attr {
        /// The rule's group.
        pub group: u32,
        /// Its priority in the group; 0 is the highest.
        pub priority: u32,
        /// The direction bits.
        #[abi(bits)]
        pub bits: u32,
    }

    /// What one item of a pattern matches.
    #[abi(c = "enum rte_flow_item_type", prefix = "RTE_FLOW_ITEM_TYPE_")]
    #[repr(transparent)]
    pub struct rte_flow_item_type(pub c_uint);

    impl rte_flow_item_type {
        /// The end of the pattern.
        pub const END: Self = Self(0);
        /// Nothing: a placeholder.
        pub const VOID: Self = Self(1);
        /// An Ethernet header.
        pub const ETH: Self = Self(6);
        /// A VLAN tag.
        pub const VLAN: Self = Self(7);
        /// An IPv4 header.
        pub const IPV4: Self = Self(8);
        /// An IPv6 header.
        pub const IPV6: Self = Self(9);
        /// A UDP header.
        pub const UDP: Self = Self(11);
        /// A TCP header.
        pub const TCP: Self = Self(12);
    }

    /// One item of a pattern: a header to match, as a value, a range's end and a mask.
    #[abi(c = "struct rte_flow_item")]
    #[repr(C)]
    pub struct rte_flow_item {
        /// What the item matches.
        pub r#type: rte_flow_item_type,
        /// The value to match; a structure of the item's type.
        pub spec: *const c_void,
        /// The end of a range that starts at `spec`.
        pub last: *const c_void,
        /// Which bits of `spec` count.
        pub mask: *const c_void,
    }

    /// What one action of a rule does.
    #[abi(c = "enum rte_flow_action_type", prefix = "RTE_FLOW_ACTION_TYPE_")]
    #[repr(transparent)]
    pub struct rte_flow_action_type(pub c_uint);

    impl rte_flow_action_type {
        /// The end of the actions.
        pub const END: Self = Self(0);
        /// Nothing: a placeholder.
        pub const VOID: Self = Self(1);
        /// Marks the packet with a number.
        pub const MARK: Self = Self(4);
        /// Sends the packet to one queue.
        pub const QUEUE: Self = Self(6);
        /// Drops the packet.
        pub const DROP: Self = Self(7);
        /// Counts the packet.
        pub const COUNT: Self = Self(8);
        /// Spreads packets over queues by hash.
        pub const RSS: Self = Self(9);
    }

    /// One action of a rule.
    #[abi(c = "struct rte_flow_action")]
    #[repr(C)]
    pub struct rte_flow_action {
        /// What the action does.
        pub r#type: rte_flow_action_type,
        /// Its configuration; a structure of the action's type.
        pub conf: *const c_void,
    }

    /// Which part of a rule a failure is about.
    #[abi(c = "enum rte_flow_error_type", prefix = "RTE_FLOW_ERROR_TYPE_")]
    #[repr(transparent)]
    pub struct rte_flow_error_type(pub c_uint);

    impl rte_flow_error_type {
        /// No error.
        pub const NONE: Self = Self(0);
        /// The cause is not said.
        pub const UNSPECIFIED: Self = Self(1);
        /// The rule's handle.
        pub const HANDLE: Self = Self(2);
        /// The attributes.
        pub const ATTR: Self = Self(8);
        /// An item.
        pub const ITEM: Self = Self(13);
        /// An action.
        pub const ACTION: Self = Self(16);
    }

    /// What a failed flow call fills in. All zeros, the default, says "no error" with a null
    /// message: what a call a test refused leaves.
    #[abi(c = "struct rte_flow_error")]
    #[repr(C)]
    pub struct rte_flow_error {
        /// Which part of the rule the failure is about.
        pub r#type: rte_flow_error_type,
        /// The object in the caller's rule that caused it, or null.
        pub cause: *const c_void,
        /// A message, or null.
        pub message: *const c_char,
    }
}

impl rte_flow_attr {
    /// The bit of `bits` for a rule on received packets.
    pub const INGRESS: u32 = 1;
    /// The bit of `bits` for a rule on sent packets.
    pub const EGRESS: u32 = 1 << 1;
    /// The bit of `bits` for a rule on packets a switch forwards.
    pub const TRANSFER: u32 = 1 << 2;
}
