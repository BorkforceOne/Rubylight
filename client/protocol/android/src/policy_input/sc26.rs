//! JNI for the Steam Controller (2026) decisions the Android drivers share with desktop Nightjar
//! (`nightjar_policy::sc26_hid`).

use jni::JNIEnv;
use jni::objects::JClass;
use jni::sys::{jboolean, jint};
use nightjar_policy::sc26_hid::{
    STATE_SILENCE_TIMEOUT_MS, is_host_setting_reserved, state_silence_step,
};

use crate::policy::jbool;

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_limelight_nvstream_jni_NightjarInputJni_sc26HostSettingReserved(
    _: JNIEnv,
    _: JClass,
    setting_id: jint,
) -> jboolean {
    jbool(u8::try_from(setting_id).is_ok_and(is_host_setting_reserved))
}

/// One read of `waited_ms` that brought no state report, after `silent_ms` of them. The new count,
/// or -1 when the controller has been silent for too long and is to be released.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_limelight_nvstream_jni_NightjarInputJni_sc26StateSilenceStep(
    _: JNIEnv,
    _: JClass,
    silent_ms: jint,
    waited_ms: jint,
) -> jint {
    let millis = |value: jint| u32::try_from(value).unwrap_or(0);
    state_silence_step(
        millis(silent_ms),
        millis(waited_ms),
        STATE_SILENCE_TIMEOUT_MS,
    )
    .map_or(-1, |silent_ms| silent_ms as jint)
}
