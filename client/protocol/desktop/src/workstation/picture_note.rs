//! What the person reads while Work shows no picture: which side it fails on and what helps. And when
//! something they typed or clicked didn't reach the PC.

use nightjar_core::work_picture::NoPicture;
use nightjar_desktop_config::strings::en;
use nightjar_desktop_ui::ui::work::NO_WINDOW_OPEN;
use nightjar_policy::workstation::windows::LostInput;

const REFUSED: &str = en("Nightjar is trying to restore the picture from Work.");
const USELESS_ANSWER: &str = en("Nightjar is asking the PC for another picture of Work.");
const NOT_SHOWN: &str = en("This device can’t show the video from Work.");
const NONE_CAME: &str = en("Work is connected and waiting for video from the PC.");

pub const WINDOW_KEEPS_FAILING: &str =
    en("Nightjar is trying to restore one of your Work windows.");

const SOME_LOST: &str =
    en("Check the PC before continuing because it may have missed some typing or clicks.");
const CLICK_FIRST: &str = en("Click this window to send your typing to the PC.");

pub fn lost_input(lost: LostInput) -> &'static str {
    match lost {
        LostInput::Some => SOME_LOST,
        LostInput::UntilClick => CLICK_FIRST,
    }
}

pub fn words(why: NoPicture) -> &'static str {
    match why {
        NoPicture::Refused => REFUSED,
        NoPicture::UselessAnswer => USELESS_ANSWER,
        NoPicture::NotShown => NOT_SHOWN,
        NoPicture::NoneCame => NONE_CAME,
    }
}

/// Whether `notice` is one of these and goes away once a picture shows.
pub fn is_note(notice: &str) -> bool {
    [
        NO_WINDOW_OPEN,
        WINDOW_KEEPS_FAILING,
        REFUSED,
        USELESS_ANSWER,
        NOT_SHOWN,
        NONE_CAME,
    ]
    .contains(&notice)
}
