mod edit;
mod net;
mod room;
mod screen;
mod ui;

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use std::{
    io::{self, IsTerminal},
    net::SocketAddr,
};

#[derive(Parser)]
#[command(
    version,
    about,
    after_help = "Try two terminals:\n  nightwire host --name Alex 'Release review'\n  Press F3 for the join command and a private code."
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Open a private room in this terminal. Press F3 to invite a teammate.
    Host {
        /// Room title, up to 48 UTF-8 bytes
        #[arg(default_value = "Team room")]
        title: String,
        /// A short name for this session
        #[arg(long, short)]
        name: String,
        /// Use a specific LAN or VPN address for other devices. Port 0 chooses a free port.
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: SocketAddr,
    },
    /// Connect to the host. Paste the private invitation code when prompted.
    Join {
        /// Host IP and port, such as 127.0.0.1:4100
        address: SocketAddr,
        /// A short name other than the host's
        #[arg(long, short)]
        name: String,
    },
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let args = Args::parse();
    let name = match &args.command {
        Command::Host { name, .. } | Command::Join { name, .. } => name.clone(),
    };
    ensure!(
        room::valid_name(&name),
        "Use 1–16 ASCII letters, digits, dots, underscores or hyphens for your name. Start with a letter or digit."
    );
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "Open an interactive terminal to use Nightwire."
    );
    let (session, admin, ticket) = match args.command {
        Command::Host { title, bind, .. } => {
            ensure!(
                room::safe(&title, 48),
                "Choose a room title of 1–48 UTF-8 bytes without control characters."
            );
            let (session, admin) = net::host(bind, title.trim().into(), name.clone()).await?;
            (session, Some(admin), None)
        }
        Command::Join { address, .. } => {
            ensure!(
                !address.ip().is_unspecified()
                    && !address.ip().is_multicast()
                    && address.port() != 0,
                "Use the host's specific IP address and port from /invite."
            );
            let code =
                rpassword::prompt_password("Paste invitation code (hidden), then press Enter > ")?;
            let ticket = net::Ticket::parse(address, &code)?;
            drop(code);
            eprintln!("Connecting to {address}…");
            let session = net::join(&ticket, &name).await?;
            (session, None, Some(ticket))
        }
    };
    let result = ui::run(name, session, admin.as_ref(), ticket).await;
    if let Some(admin) = admin {
        admin.finish().await;
    }
    result
}

#[cfg(test)]
mod tests;
