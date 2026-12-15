//! Top Frame Detect: one native binary for the CLI, the model worker, the
//! browser connector and the Workbench.
mod cli;
mod detect;
mod formats;
mod normalize;
mod options;
mod protocol;
mod update;
#[cfg(feature = "gui")]
mod workbench;
mod workspace;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let models = workspace::model_directory();
    // Chrome starts Native Messaging hosts with the caller's origin first.
    if args.first().is_some_and(|a| a.starts_with("chrome-extension://") || a.starts_with("moz-extension://")) {
        protocol::serve(detect::Detector::new(models), true);
        return;
    }
    if args == ["--desktop"] {
        protocol::serve(detect::Detector::new(models), false);
        return;
    }
    if args.first().is_some_and(|a| a == "--update") {
        // `--auto` is the scheduled check: it honours the Workbench setting.
        if args.iter().any(|a| a == "--auto") && !workspace::Preferences::load().auto_update {
            return;
        }
        std::process::exit(match update::update() {
            Ok(Some(tag)) => {
                println!("Updated to {tag}. Restart Top Frame Detect to use it.");
                update::UPDATED
            }
            Ok(None) => {
                println!("Top Frame Detect {} is up to date.", env!("CARGO_PKG_VERSION"));
                0
            }
            Err(error) => {
                eprintln!("Update failed: {error}");
                1
            }
        });
    }
    if args.is_empty() || args[0] == "--gui" || args[0] == "--ui-smoke" {
        #[cfg(feature = "gui")]
        std::process::exit(workbench::launch(&args));
        #[cfg(not(feature = "gui"))]
        {
            eprintln!("This build has no Workbench. Run topframe-detect --help for the command line.");
            std::process::exit(2);
        }
    }
    std::process::exit(cli::main(&args, models));
}
