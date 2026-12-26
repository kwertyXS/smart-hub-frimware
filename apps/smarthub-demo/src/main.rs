use std::{env, ffi::OsStr, process::ExitCode};

fn print_help() {
    println!("SmartHub demo module");
    println!("Usage: smarthub-demo [--hello | --version | --help]");
}

fn usage_error() -> ExitCode {
    eprintln!("Unknown arguments. Run smarthub-demo --help.");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let option = args.next();
    if args.next().is_some() {
        return usage_error();
    }

    match option.as_deref() {
        None => print_help(),
        Some(arg) if arg == OsStr::new("--help") => print_help(),
        Some(arg) if arg == OsStr::new("--hello") => println!("Hello from SmartHub!"),
        Some(arg) if arg == OsStr::new("--version") => {
            println!("smarthub-demo {}", env!("CARGO_PKG_VERSION"));
        }
        _ => return usage_error(),
    }

    ExitCode::SUCCESS
}
