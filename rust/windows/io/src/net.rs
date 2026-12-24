//! Network interfaces, change notifications and QoS for the shared UDP transport.

mod changes;
mod interfaces;
mod qos;

pub use changes::InterfaceChanges;
pub(crate) use interfaces::computer_name;
pub use interfaces::{
    LanInterface, Link, advertise_addresses, default_gateways, host_name, hyper_v_adapter,
    is_vpn_adapter, lan_addresses, lan_interfaces, local_mac, routed_link, routed_link_bps,
    routed_mtu, routed_same_link, tcp_owner, unicast_addresses, vpn_addresses,
};
pub use qos::{QosFlow, warm_up_qos};
pub use rubylight_transport::*;

#[cfg(test)]
mod tests;
