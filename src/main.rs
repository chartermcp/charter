mod serve;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "nido", version, about = "Nido CLI")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the HTTP server
    Serve {
        /// Address to bind to
        #[arg(short, long, default_value = "0.0.0.0:3000")]
        addr: String,
    },
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Command::Serve { addr } => serve::run(&addr).await,
    }
}
