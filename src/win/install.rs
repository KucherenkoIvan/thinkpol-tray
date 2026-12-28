//! What only an administrator can do, which `thinkpol.exe` does after
//! Windows' own question.

use super::Options;
use crate::model::{Answer, Ask};

/// Whether this app takes the place of the one that runs as this process.
pub fn replaces(_: u32) -> bool {
    false
}

pub fn ask(_: Ask, _: &Options) -> Answer {
    Answer::Failed
}
