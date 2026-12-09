use std::process::ExitCode;

#[cfg(windows)]
mod activation;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod instance;
#[cfg(windows)]
mod native_drop;
#[cfg(windows)]
mod native_input;
#[cfg(windows)]
mod window_geometry;

fn main() -> ExitCode {
    #[cfg(windows)]
    {
        let installation = if cfg!(feature = "installed") {
            archeion::storage_paths::Installation::Installed
        } else {
            archeion::storage_paths::Installation::Development
        };
        let mut args = std::env::args_os().skip(1).peekable();
        let external = args.peek().is_some();
        let result = activation::Request::from_args(args).and_then(|request| {
            host::run(
                installation.identity(),
                request,
                installation,
                archeion::storage_paths::local_app_data,
            )
        });
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                if external {
                    activation::report_file_error(&error);
                } else {
                    eprintln!("Could not start Archeion: {error}");
                }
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
