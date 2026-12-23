//! What the tests of several modules share.

/// Checks that `$check` accepts `$valid` and refuses it after any one of the changes. A failure
/// names the change.
macro_rules! refuses_each {
    ($valid:expr, $check:expr, |$value:ident| [$($change:expr),+ $(,)?] $(,)?) => {{
        let valid = $valid;
        let check = $check;
        check(&valid).expect("the unchanged value is accepted");
        $({
            let mut $value = valid.clone();
            $change;
            assert!(check(&$value).is_err(), "accepted after {}", stringify!($change));
        })+
    }};
}
pub(crate) use refuses_each;
