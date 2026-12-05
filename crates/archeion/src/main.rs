use std::process::ExitCode;

#[cfg(windows)]
mod host;
#[cfg(windows)]
mod instance;

fn main() -> ExitCode {
    #[cfg(windows)]
    {
        let installation = if cfg!(feature = "installed") {
            archeion::storage_paths::Installation::Installed
        } else {
            archeion::storage_paths::Installation::Development
        };
        if std::env::args_os().nth(1).is_some() {
            eprintln!("This build does not accept launch arguments.");
            return ExitCode::FAILURE;
        }
        match host::run(installation.identity(), move || {
            archeion::storage_paths::open_preferences(installation)
        }) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Could not start Archeion: {error}");
                ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("Archeion requires Windows.");
        ExitCode::FAILURE
    }
}
