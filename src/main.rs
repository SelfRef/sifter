mod cli;
mod commands;
mod executor;
mod metadata;
mod model;
mod planner;
mod report;
mod scanner;
mod template;

use clap::Parser;

fn main() {
    let cli = cli::Cli::parse();
    let result = match &cli.command {
        cli::Command::Organize(args) => commands::organize::run(args),
    };
    let code = match result {
        Ok(status) => status.code(),
        Err(err) => {
            eprintln!("error: {err:#}");
            1
        }
    };
    std::process::exit(code);
}
