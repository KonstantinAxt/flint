use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

mod client;
mod config;
mod filetransfer;
mod install;
mod iroh_ep;
mod pair;
mod proto;
mod pty;
mod server;
mod session;
mod version;

#[derive(Parser)]
#[command(name = "flint", version, about = "P2P shell pipe over iroh")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Print version and protocol info
    Version,
    /// Start the server, or install/uninstall it as a system service
    Server {
        #[command(subcommand)]
        action: Option<ServerCommands>,
    },
    /// Connect to a server — ticket required on first pair, omit to reconnect
    Connect {
        /// Pairing ticket from `flint server`; omit to reconnect the last known server
        ticket: Option<String>,
    },
    /// Send a file to the server
    Send {
        /// File to send
        file: PathBuf,
        /// Pairing ticket (omit to use the last known server)
        ticket: Option<String>,
    },
    /// Pull a file from the server
    Pull {
        /// Remote path to pull (e.g. /home/user/report.pdf)
        remote_path: String,
        /// Pairing ticket (omit to use the last known server)
        ticket: Option<String>,
    },
}

#[derive(Subcommand)]
enum ServerCommands {
    /// Install flint server as a system service (launchd on macOS, systemd on Linux)
    Install,
    /// Remove the flint server system service
    Uninstall,
    /// List all paired devices
    Devices,
    /// Revoke a paired device by NodeId or unique prefix
    Revoke {
        /// Full NodeId or unique prefix (e.g. first 8 chars)
        id: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "error".into()),
        )
        .init();

    let cli = Cli::parse();
    match cli.command {
        Commands::Version => {
            println!("{}", version::version_info());
            Ok(())
        }
        Commands::Server { action } => match action {
            None => server::run().await,
            Some(ServerCommands::Install) => install::install().map_err(Into::into),
            Some(ServerCommands::Uninstall) => install::uninstall().map_err(Into::into),
            Some(ServerCommands::Devices) => pair::list_devices_cmd().map_err(Into::into),
            Some(ServerCommands::Revoke { id }) => pair::revoke_device_cmd(&id).map_err(Into::into),
        },
        Commands::Connect { ticket } => client::connect(ticket.as_deref()).await,
        Commands::Send { file, ticket } => {
            let (node_id, relay_url) = resolve_server(ticket.as_deref())?;
            filetransfer::send_file(&file, &node_id, &relay_url).await
        }
        Commands::Pull { remote_path, ticket } => {
            let (node_id, relay_url) = resolve_server(ticket.as_deref())?;
            filetransfer::pull_file(&remote_path, &node_id, &relay_url).await
        }
    }
}

/// Resolve `(node_id, relay_url)` from a ticket or the persisted last-server file.
fn resolve_server(ticket: Option<&str>) -> Result<(String, String)> {
    if let Some(t) = ticket {
        let (node_id, relay_url, _token) =
            pair::decode_ticket(t).map_err(|e| anyhow::anyhow!("parse ticket: {e}"))?;
        return Ok((node_id, relay_url));
    }

    let s = config::load_last_server()
        .ok_or_else(|| anyhow::anyhow!("no known server — run `flint connect <ticket>` first"))?;
    Ok((s.node_id, s.relay_url))
}
