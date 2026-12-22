use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use crate::diagnostics::{DiagnosticEngine, Finding};
use crate::typed::Typed;

/// How long a keystroke's diagnostics wait for rust-analyzer before the syntactic ones
/// go out (the typed ones follow when ready). Warm answers take milliseconds.
const TYPED_WAIT: Duration = Duration::from_millis(250);

pub struct ModernizeServer {
    inner: Arc<Inner>,
}

struct Inner {
    client: Client,
    documents: RwLock<HashMap<Url, Doc>>,
    /// Replaced once the workspace is loaded.
    engine: RwLock<Arc<DiagnosticEngine>>,
    root: OnceLock<PathBuf>,
    typed: OnceLock<Typed>,
}

struct Doc {
    text: String,
    version: Option<i32>,
    /// What was last published, for hover.
    findings: Vec<Finding>,
}

impl ModernizeServer {
    pub fn new(client: Client) -> Self {
        Self {
            inner: Arc::new(Inner {
                client,
                documents: RwLock::new(HashMap::new()),
                engine: RwLock::new(Arc::new(DiagnosticEngine::new())),
                root: OnceLock::new(),
                typed: OnceLock::new(),
            }),
        }
    }
}

impl Inner {
    fn typed(&self) -> Option<&Typed> {
        self.typed.get()
    }

    /// Scan the document, settle its method findings with rust-analyzer when it's loaded,
    /// and publish.
    async fn publish(&self, url: &Url) {
        let Some((text, version)) = self
            .documents
            .read()
            .await
            .get(url)
            .map(|d| (d.text.clone(), d.version))
        else {
            return;
        };
        let Ok(path) = url.to_file_path() else { return };
        let engine = self.engine.read().await.clone();
        let typed = self.typed().filter(|t| t.is_ready());
        let started = Instant::now();
        let mut findings = engine.scan(&path, &text, typed.is_some());

        if let Some(typed) = typed {
            let queries = DiagnosticEngine::queries(&path, &findings);
            if !queries.is_empty() {
                let count = queries.len();
                let mut pending = Box::pin(typed.resolve(url.clone(), queries));
                let answers = match tokio::time::timeout(TYPED_WAIT, &mut pending).await {
                    Ok(answers) => answers,
                    Err(_) => {
                        self.send(
                            url,
                            version,
                            &text,
                            findings.iter().filter(|f| !f.unconfirmed),
                        )
                        .await;
                        pending.await
                    }
                };
                // `None`: a newer edit of this document took over.
                let Some(answers) = answers else { return };
                let stats = cargo_modernize::resolve::apply_to(&mut findings, answers);
                self.client
                    .log_message(
                        MessageType::LOG,
                        format!(
                            "typed v{}: {count} quer(ies) in {:?}: {} confirmed, {} dropped, {} unresolved",
                            version.unwrap_or(-1),
                            started.elapsed(),
                            stats.confirmed,
                            stats.dropped,
                            stats.unresolved
                        ),
                    )
                    .await;
            }
        }
        // Unconfirmed findings only exist for a resolver to confirm.
        self.send(
            url,
            version,
            &text,
            findings.iter().filter(|f| !f.unconfirmed),
        )
        .await;
    }

    /// Publish, unless the document changed since `version` was scanned.
    async fn send(
        &self,
        url: &Url,
        version: Option<i32>,
        text: &str,
        findings: impl Iterator<Item = &cargo_modernize::scan::Finding>,
    ) {
        let converted: Vec<Finding> = findings
            .map(|f| DiagnosticEngine::convert(f, text))
            .collect();
        let diagnostics = converted.iter().map(diagnostic).collect();
        {
            let mut docs = self.documents.write().await;
            match docs.get_mut(url) {
                Some(doc) if doc.version == version => doc.findings = converted,
                _ => return,
            }
        }
        self.client
            .publish_diagnostics(url.clone(), diagnostics, version)
            .await;
    }

    async fn republish_all(&self) {
        let urls: Vec<Url> = self.documents.read().await.keys().cloned().collect();
        for url in urls {
            self.publish(&url).await;
        }
    }

    /// Load the workspace for crate-aware rules, then rust-analyzer in the background.
    async fn load(self: Arc<Self>) {
        let Some(root) = self.root.get().cloned() else {
            return;
        };
        let loaded = tokio::task::spawn_blocking(move || DiagnosticEngine::load(&root)).await;
        match loaded {
            Ok(Ok(engine)) => {
                let root = engine
                    .workspace_root()
                    .map(|r| r.display().to_string())
                    .unwrap_or_default();
                *self.engine.write().await = Arc::new(engine);
                self.client
                    .log_message(
                        MessageType::INFO,
                        format!("cargo-modernize: workspace loaded: {root}"),
                    )
                    .await;
            }
            Ok(Err(e)) => {
                self.client
                    .log_message(
                        MessageType::WARNING,
                        format!("cargo-modernize: no workspace: {e:#}"),
                    )
                    .await
            }
            Err(e) => {
                self.client
                    .log_message(MessageType::ERROR, format!("cargo-modernize: {e}"))
                    .await
            }
        }
        self.republish_all().await;

        {
            if std::env::var("CARGO_MODERNIZE_TYPED").is_ok_and(|v| v == "0") {
                return;
            }
            let Some(root) = self.engine.read().await.workspace_root().map(PathBuf::from) else {
                return;
            };
            let handle = tokio::runtime::Handle::current();
            let inner = self.clone();
            let typed = Typed::spawn(root, move |result| {
                handle.spawn(async move {
                    let message = match result {
                        Ok(status) => format!("cargo-modernize: {status}"),
                        Err(e) => format!("cargo-modernize: rust-analyzer failed to load: {e}"),
                    };
                    inner.client.log_message(MessageType::INFO, message).await;
                    inner.republish_all().await;
                });
            });
            let _ = self.typed.set(typed);
            // Edits from before the worker existed.
            if let Some(typed) = self.typed() {
                for (url, doc) in self.documents.read().await.iter() {
                    if let Ok(path) = url.to_file_path() {
                        typed.change(path, doc.text.clone());
                    }
                }
            }
        }
    }

    /// Store the new text (and tell rust-analyzer) before scanning it.
    async fn update(&self, url: &Url, version: Option<i32>, text: String) {
        if let (Some(typed), Ok(path)) = (self.typed(), url.to_file_path()) {
            typed.change(path, text.clone());
        }
        let mut docs = self.documents.write().await;
        let findings = docs.remove(url).map(|d| d.findings).unwrap_or_default();
        docs.insert(
            url.clone(),
            Doc {
                text,
                version,
                findings,
            },
        );
    }
}

fn diagnostic(f: &Finding) -> Diagnostic {
    let severity = match f.level {
        cargo_modernize::Level::Deny => DiagnosticSeverity::ERROR,
        cargo_modernize::Level::Warn => DiagnosticSeverity::WARNING,
        cargo_modernize::Level::Suggest => DiagnosticSeverity::HINT,
        cargo_modernize::Level::Off => DiagnosticSeverity::INFORMATION,
    };
    Diagnostic {
        range: f.range,
        severity: Some(severity),
        code: Some(NumberOrString::String(f.rule_id.clone())),
        code_description: None,
        source: Some("cargo-modernize".into()),
        message: f.message.clone(),
        related_information: None,
        tags: None,
        data: serde_json::to_value(f).ok(),
    }
}

#[tower_lsp::async_trait]
impl LanguageServer for ModernizeServer {
    async fn initialize(
        &self,
        params: InitializeParams,
    ) -> tower_lsp::jsonrpc::Result<InitializeResult> {
        #[allow(deprecated)] // `root_uri` is still what most clients send
        let root = params
            .workspace_folders
            .as_ref()
            .and_then(|f| f.first())
            .map(|f| f.uri.clone())
            .or(params.root_uri)
            .and_then(|u| u.to_file_path().ok());
        if let Some(root) = root {
            let _ = self.inner.root.set(root);
        }
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                code_action_provider: Some(CodeActionProviderCapability::Options(
                    CodeActionOptions {
                        resolve_provider: Some(false),
                        code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
                        ..Default::default()
                    },
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                ..ServerCapabilities::default()
            },
            ..InitializeResult::default()
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        tokio::spawn(self.inner.clone().load());
    }

    async fn shutdown(&self) -> tower_lsp::jsonrpc::Result<()> {
        if let Some(typed) = self.inner.typed() {
            typed.unshare();
        }
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let doc = params.text_document;
        self.inner
            .update(&doc.uri, Some(doc.version), doc.text)
            .await;
        self.inner.publish(&doc.uri).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let DidChangeTextDocumentParams {
            text_document,
            content_changes,
        } = params;
        let Some(mut text) = self
            .inner
            .documents
            .read()
            .await
            .get(&text_document.uri)
            .map(|d| d.text.clone())
        else {
            return;
        };
        for change in content_changes {
            match change.range {
                // FULL sync means whole documents; apply ranges if a client sends them anyway.
                Some(range) => text = apply_edit(&text, &range, &change.text),
                None => text = change.text,
            }
        }
        self.inner
            .update(&text_document.uri, Some(text_document.version), text)
            .await;
        self.inner.publish(&text_document.uri).await;
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        self.inner.publish(&params.text_document.uri).await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.inner.documents.write().await.remove(&uri);
        if let (Some(typed), Ok(path)) = (self.inner.typed(), uri.to_file_path()) {
            typed.close(path);
        }
        self.inner
            .client
            .publish_diagnostics(uri, Vec::new(), None)
            .await;
    }

    async fn hover(&self, params: HoverParams) -> tower_lsp::jsonrpc::Result<Option<Hover>> {
        let HoverParams {
            text_document_position_params: at,
            ..
        } = params;
        let docs = self.inner.documents.read().await;
        let Some(doc) = docs.get(&at.text_document.uri) else {
            return Ok(None);
        };
        let p = at.position;
        let inside = |r: &Range| {
            (r.start.line, r.start.character) <= (p.line, p.character)
                && (p.line, p.character) <= (r.end.line, r.end.character)
        };
        Ok(doc
            .findings
            .iter()
            .find(|f| inside(&f.range))
            .map(|f| Hover {
                contents: HoverContents::Markup(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: match &f.suggestion {
                        Some(new_way) => {
                            format!("**{}**\n\n{}\n\nNew: `{new_way}`", f.rule_id, f.message)
                        }
                        None => format!("**{}**\n\n{}", f.rule_id, f.message),
                    },
                }),
                range: Some(f.range),
            }))
    }

    async fn code_action(
        &self,
        params: CodeActionParams,
    ) -> tower_lsp::jsonrpc::Result<Option<CodeActionResponse>> {
        let CodeActionParams {
            text_document: text_document_identifier,
            range,
            context,
            ..
        } = params;

        let mut actions = Vec::new();

        for diagnostic in context.diagnostics {
            let rule_id = match &diagnostic.code {
                Some(NumberOrString::String(s)) => s.clone(),
                Some(NumberOrString::Number(n)) => n.to_string(),
                None => continue,
            };

            // The `data` field carries the serialized `Finding`.
            let finding: Option<Finding> = diagnostic
                .data
                .as_ref()
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            if finding.is_none() {
                continue;
            }

            let finding = finding.unwrap();
            if finding.suggestion.is_none() {
                continue; // no mechanical fix available
            }

            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: format!("Apply cargo-modernize fix: {rule_id}"),
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: Some(vec![diagnostic]),
                edit: Some(WorkspaceEdit {
                    changes: Some(HashMap::from([(
                        text_document_identifier.uri.clone(),
                        vec![TextEdit {
                            range,
                            new_text: finding.suggestion.unwrap_or_default(),
                        }],
                    )])),
                    document_changes: None,
                    change_annotations: None,
                }),
                command: None,
                data: None,
                is_preferred: Some(true),
                disabled: None,
            }));
        }

        Ok(Some(actions))
    }
}

/// Replace `[range]` in `doc` with `text`. Simplistic whole-document replacement
/// when the range covers everything; otherwise does a naive splice.
fn apply_edit(doc: &str, range: &Range, text: &str) -> String {
    let start = line_col_to_byte_offset(
        doc,
        range.start.line as usize,
        range.start.character as usize,
    );
    let end = line_col_to_byte_offset(doc, range.end.line as usize, range.end.character as usize);
    let mut out = doc.to_string();
    out.replace_range(start..end, text);
    out
}

/// Convert a line/column to a byte offset (UTF-8 aware).
fn line_col_to_byte_offset(source: &str, line: usize, col: usize) -> usize {
    source
        .lines()
        .take(line)
        .map(|l| l.len() + 1) // +1 for the newline
        .sum::<usize>()
        .saturating_add(col.min(source[..].len()))
}
