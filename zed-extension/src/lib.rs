use zed_extension_api::{self as zed, LanguageServerId, Result};

struct SquintExtension;

impl zed::Extension for SquintExtension {
    fn new() -> Self {
        Self
    }

    fn language_server_command(
        &mut self,
        _id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let command = worktree
            .which("cargo-squint-lsp")
            .ok_or("cargo-squint-lsp not on PATH; run `cargo install --path cargo-squint-lsp`")?;
        Ok(zed::Command {
            command,
            args: vec![],
            env: worktree.shell_env(),
        })
    }
}

zed::register_extension!(SquintExtension);
