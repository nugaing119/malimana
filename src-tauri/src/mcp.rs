use crate::transcript_store::LibrarySharing;
use serde::Serialize;

#[cfg(unix)]
mod link;
#[cfg(unix)]
mod unix;

#[cfg(unix)]
pub use unix::{run_linked, run_stdio, Mcp};

#[derive(Serialize)]
pub struct McpAccess {
    /// Last successful authenticated tool request in this app session only.
    pub last_request_ms: Option<u64>,
    pub last_codex_request_ms: Option<u64>,
    pub share_unavailable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<std::path::PathBuf>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub socket: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    pub shared_library: Option<SharedLibraryItem>,
}

#[derive(Serialize)]
pub struct SharedLibraryItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_request: Option<crate::transcript_store::DraftRequest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<crate::transcript_store::AgentView>,
    pub number: i64,
    pub title: String,
    pub revision: i64,
}

#[cfg(not(unix))]
pub struct Mcp;

#[cfg(not(unix))]
impl Mcp {
    pub fn new(_: LibrarySharing) -> Self {
        Self
    }
    pub fn status(&self) -> Option<McpAccess> {
        None
    }
    pub async fn enable(&mut self) -> Result<McpAccess, String> {
        Err("현재 로컬 MCP는 Mac에서 지원합니다.".into())
    }
    pub async fn shutdown(&mut self) {}
    pub async fn disable(&mut self) -> Result<(), String> {
        Ok(())
    }
    pub async fn enable_link(&mut self, _: &std::path::Path) -> Result<McpAccess, String> {
        self.enable().await
    }
    pub async fn resume_link(&mut self, _: &std::path::Path) -> Result<Option<McpAccess>, String> {
        Ok(None)
    }
    pub async fn share_and_request(
        &mut self,
        _: crate::transcript_store::TranscriptStore,
        _: crate::transcript_store::DraftApproval,
    ) -> Result<(), String> {
        self.enable().await.map(|_| ())
    }
    pub fn revoke_library(&mut self) {}
    pub async fn share_library_with(
        &mut self,
        _: crate::transcript_store::TranscriptStore,
        _: i64,
        _: i64,
        _: crate::transcript_store::AgentOptions,
    ) -> Result<(), String> {
        self.enable().await.map(|_| ())
    }
    pub async fn share_library(
        &mut self,
        _: crate::transcript_store::TranscriptStore,
        _: i64,
        _: i64,
    ) -> Result<(), String> {
        self.enable().await.map(|_| ())
    }
}

#[cfg(not(unix))]
pub fn run_stdio(_: Option<std::ffi::OsString>) -> i32 {
    eprintln!("Local MCP is unavailable on this platform.");
    2
}
