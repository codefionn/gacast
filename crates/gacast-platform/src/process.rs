//! Helper programs gacast starts, such as the user's FFmpeg.

use std::path::Path;
use std::process::Command;

/// A command for `program` that opens no window of its own. A GUI app on Windows that starts
/// a console program would flash a console window for each run without the flag.
#[must_use]
pub fn background_command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        /// `CREATE_NO_WINDOW` from the Win32 process creation flags.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}
