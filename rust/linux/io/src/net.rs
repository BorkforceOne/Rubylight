//! Network interfaces, change notifications and QoS for the shared UDP transport.

mod changes;
mod interfaces;
mod netlink;
mod qos;

pub use changes::InterfaceChanges;
pub use interfaces::{
    LanInterface, Link, advertise_addresses, default_gateways, host_name, hyper_v_adapter,
    lan_addresses, lan_interfaces, local_mac, routed_link, routed_link_bps, routed_mtu,
    routed_same_link, tcp_owner, unicast_addresses, vpn_addresses,
};
pub(crate) use interfaces::{
    adapter_addresses, advertised_interfaces, default_metric, hardware, physical_names, sysfs,
    wireless,
};
pub use qos::{QosFlow, warm_up_qos};
pub use rubylight_transport::*;
