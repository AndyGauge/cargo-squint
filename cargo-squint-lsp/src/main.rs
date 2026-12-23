use anyhow::Result;
use cargo_squint_lsp::SquintServer;
use tower_lsp::{LspService, Server};

fn main() -> Result<()> {
    // `cargo-squint-lsp --daemon`: the user's shared rust-analyzer daemon, which language
    // servers start (detached) when none is running.
    if std::env::args().skip(1).any(|a| a == "--daemon") {
        let options = cargo_squint_ra::Options::default();
        return cargo_squint_ra::daemon::run(None, &options, cargo_squint_ra::daemon::idle_timeout());
    }
    tokio::runtime::Runtime::new()?.block_on(async {
        let stdin = tokio::io::stdin();
        let stdout = tokio::io::stdout();
        let (service, socket) = LspService::build(SquintServer::new).finish();
        Server::new(stdin, stdout, socket).serve(service).await;
    });
    Ok(())
}
