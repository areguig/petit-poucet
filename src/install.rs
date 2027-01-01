use std::path::Path;

// Homebrew starts the binary through a link in its bin folder.
pub fn is_homebrew(exe: &Path) -> bool {
    dunce::canonicalize(exe).is_ok_and(|exe| {
        exe.ends_with("bin/petit-poucet")
            && exe
                .ancestors()
                .nth(3)
                .is_some_and(|keg| keg.ends_with("Cellar/petit-poucet"))
    })
}

// The command that updates the running binary, the way it was installed.
pub fn update_command() -> &'static str {
    if std::env::current_exe().is_ok_and(|exe| is_homebrew(&exe)) {
        "brew upgrade petit-poucet && petit-poucet setup"
    } else {
        "petit-poucet update"
    }
}
