mod client;
mod grammar;
mod store;
mod tmux;
mod types;

use client::cli::Cli;
use grammar::CliError;

fn execute(cli: Cli) -> Result<(), CliError> {
    client::cli::run_client(cli)
}

fn main() {
    std::process::exit(grammar::run::<Cli>(std::env::args_os().collect(), execute));
}
