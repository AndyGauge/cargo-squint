use anyhow::Result;
use cargo_squint_lsp::SquintServer;
use tower_lsp::{LspService, Server};

#[tokio::main]
async fn main() -> Result<()> {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let (service, socket) = LspService::build(|client| SquintServer::new(client)).finish();

    Server::new(stdin, stdout, socket).serve(service).await;
    Ok(())
}
