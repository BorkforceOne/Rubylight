//! Linux's side of the rule for PCs that go down once a mouse is removed: only Windows with
//! VirtualBox Guest Additions does (#362), so nothing is left out here.

use butterpollo_input_policy::input_policy::Policy;
use butterpollo_session::session::Warnings;

pub(super) fn warn(_: &Warnings) {}

/// `policy` as this PC can carry it out: all of it.
pub(super) fn for_this_pc(policy: Policy) -> Policy {
    policy
}
