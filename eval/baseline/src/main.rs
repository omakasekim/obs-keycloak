use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match kc_baseline::cli::run(&args) {
        Ok(latency) => {
            println!("latency_samples={latency}");
            ExitCode::SUCCESS
        }
        Err(kc_baseline::cli::Failure::Help) => {
            eprintln!("{}", kc_baseline::cli::USAGE);
            ExitCode::SUCCESS
        }
        Err(kc_baseline::cli::Failure::Usage(message)) => {
            eprintln!("kc-baseline: {message}\n{}", kc_baseline::cli::USAGE);
            ExitCode::from(2)
        }
        Err(kc_baseline::cli::Failure::Run(message)) => {
            eprintln!("kc-baseline: {message}");
            ExitCode::FAILURE
        }
    }
}
