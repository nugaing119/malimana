//! One volatile hand-off per explicit MCP grant. There is deliberately no
//! persistence, read-back over MCP or path to the document writer here.
use super::{Client, Grant, LibrarySharing};
use crate::history::HistoryError;
use crate::transcript_store::notes;
use crate::transcript_store::{DocumentType, NoteBody, NoteEntry};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const UNAVAILABLE: &str = "요청과 공유 범위가 다르거나 종료됐습니다. 보관함에서 다시 확인하세요.";
const INVALID: &str = "초안의 문서 유형, 내용, 길이와 발언 순번을 확인하세요.";

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftApproval {
    pub number: i64,
    pub revision: i64,
    pub correction: Option<i64>,
    pub document_type: Option<DocumentType>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftTarget {
    pub number: i64,
    pub revision: i64,
    pub view_id: Option<String>,
}
#[derive(Clone, Serialize)]
pub struct DraftRequest {
    pub request_id: String,
    /// null means automatic classification.
    pub document_type: Option<DocumentType>,
    pub ready: bool,
    /// Desktop only. The MCP listing must not disclose local note history.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<i64>,
}
#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(unix, derive(rmcp::schemars::JsonSchema))]
#[cfg_attr(unix, schemars(crate = "rmcp::schemars"))]
#[serde(deny_unknown_fields)]
pub struct IncomingDraft {
    /// Exact one-time draft_request.request_id from list_shared_library.
    pub request_id: String,
    pub number: i64,
    pub revision: i64,
    /// Pass the current view.id if present.
    pub view_id: Option<String>,
    /// Approved view.correction, or null for original captions.
    pub correction: Option<i64>,
    pub document_type: DocumentType,
    pub title: String,
    /// Cite at least one real caption sequence per entry.
    pub entries: Vec<NoteEntry>,
}
// Per-request delivery progress. Keep no transcript, and never transfer a
// cursor to a replacement request. Sequence zero is a real cursor.
enum Pages {
    Next(Option<i64>),
    Complete,
}

struct Pending {
    pages: Pages,
    // One opaque receipt for the response awaiting acknowledgement.
    offered: Option<(String, Pages)>,
    request: DraftRequest,
    draft: Option<IncomingDraft>,
}
#[derive(Default)]
pub(super) struct Inbox(Mutex<Option<Pending>>);
impl Inbox {
    pub(super) fn reading(&self, query: &super::CaptionQuery) -> Option<String> {
        if query.from_ms.unwrap_or(0) != 0 || query.until_ms.is_some() {
            return None;
        }
        let slot = self.0.lock().unwrap();
        let pending = slot.as_ref()?;
        match pending.pages {
            Pages::Next(after) if query.after_sequence <= after => {
                Some(pending.request.request_id.clone())
            }
            _ => None,
        }
    }

    pub(super) fn offer(&self, id: &str, response: &super::AgentResponse) -> Option<String> {
        let mut slot = self.0.lock().unwrap();
        let pending = slot.as_mut().filter(|p| p.request.request_id == id)?;
        let Pages::Next(previous) = pending.pages else {
            return None;
        };
        let next = match response {
            super::AgentResponse::Whole(_) => None,
            super::AgentResponse::Page { page, .. } => page.next_after_sequence,
        };
        let progress = match next {
            None => Pages::Complete,
            Some(seq) => {
                let cursor = i64::try_from(seq).ok()?;
                if Some(cursor) <= previous {
                    return None;
                }
                Pages::Next(Some(cursor))
            }
        };
        let receipt = Uuid::new_v4().to_string();
        pending.offered = Some((receipt.clone(), progress));
        Some(receipt)
    }

    pub(super) fn status(&self) -> Option<DraftRequest> {
        self.0.lock().unwrap().as_ref().map(|p| DraftRequest {
            base: None,
            document_type: p
                .draft
                .as_ref()
                .map(|d| d.document_type)
                .or(p.request.document_type),
            ..p.request.clone()
        })
    }
}

impl Grant {
    fn new_request(&self, document_type: Option<DocumentType>) -> Result<Pending, String> {
        let scope = &self.selection;
        let snapshot = self
            .store
            .live_library_snapshot(scope.number, Some(scope.revision))
            .map_err(|_| UNAVAILABLE)?;
        if snapshot.session.summary.finished_at.is_none() {
            return Err("자막을 종료하고 최종 저장한 뒤 요청하세요.".into());
        }
        let db = self.store.conn().map_err(|e| e.to_string())?;
        let base = notes::current(&db, scope.number)
            .map_err(|e| e.to_string())?
            .map_or(0, |v| v.edition);
        let request = DraftRequest {
            base: Some(base),
            request_id: Uuid::new_v4().to_string(),
            document_type,
            ready: false,
        };
        Ok(Pending {
            pages: Pages::Next(None),
            offered: None,
            request,
            draft: None,
        })
    }
}

impl LibrarySharing {
    // Only the desktop can approve. Neither a partial grant nor a draft is
    // visible until the finished recording, correction and request all pass.
    #[cfg(unix)]
    pub(crate) fn share_for_draft(
        &self,
        store: crate::transcript_store::TranscriptStore,
        key: String,
        approval: DraftApproval,
    ) -> Result<(), String> {
        let DraftApproval {
            number,
            revision,
            correction,
            document_type,
        } = approval;
        let mut grants = self.0.write().unwrap();
        let current = &mut grants[Client::Mcp as usize];
        if let Some(old) = current {
            match old.active() {
                Err(HistoryError::Conflict) => {}
                Err(err) => return Err(err.to_string()),
                Ok(()) => {
                    return Err(
                        "이미 공유 중인 기록이 있습니다. 보관함에서 공유 상태를 확인하세요.".into(),
                    )
                }
            }
        }
        let options = crate::transcript_store::AgentOptions {
            correction,
            ..Default::default()
        };
        let mut grant = Grant::approve(store, number, revision, key, options)?;
        let pending = grant.new_request(document_type)?;
        grant.inbox = Inbox(Mutex::new(Some(pending)));
        *current = Some(Arc::new(grant));
        Ok(())
    }

    fn with_inbox<T>(
        &self,
        target: &DraftTarget,
        operation: impl FnOnce(&Grant, &mut Option<Pending>) -> Result<T, String>,
    ) -> Result<T, String> {
        // Hold through the transition. Replacing/revoking a grant takes the
        // matching write lock and drops the old grant's inbox.
        let grants = self.0.read().unwrap();
        let grant = grants[Client::Mcp as usize].as_ref().ok_or(UNAVAILABLE)?;
        let scope = &grant.selection;
        if scope.number != target.number
            || scope.revision != target.revision
            || scope.view.as_ref().map(|v| &v.id) != target.view_id.as_ref()
        {
            return Err(UNAVAILABLE.into());
        }
        let mut slot = grant.inbox.0.lock().unwrap();
        let active = grant.active();
        if let Err(err) = active {
            if matches!(err, HistoryError::Conflict) {
                *slot = None;
                return Err(UNAVAILABLE.into());
            }
            return Err("보관함을 읽지 못했습니다. 잠시 뒤 다시 확인하세요.".into());
        }
        operation(grant, &mut slot)
    }
    #[cfg(unix)]
    pub(crate) fn confirm_page(&self, key: &str, receipt: &str) -> bool {
        let grants = self.0.read().unwrap();
        let Some(grant) = grants[Client::Mcp as usize]
            .as_ref()
            .filter(|g| g.selection.key == key)
        else {
            return false;
        };
        let mut slot = grant.inbox.0.lock().unwrap();
        let Some(pending) = slot.as_mut() else {
            return false;
        };
        if pending
            .offered
            .as_ref()
            .is_some_and(|(token, _)| token == receipt)
        {
            pending.pages = pending.offered.take().unwrap().1;
            return true;
        }
        false
    }

    pub fn request_draft(
        &self,
        target: &DraftTarget,
        document_type: Option<DocumentType>,
    ) -> Result<DraftRequest, String> {
        self.with_inbox(target, |grant, slot| {
            if slot.is_some() {
                return Err("이미 진행 중인 초안 요청이 있습니다.".into());
            }
            let pending = grant.new_request(document_type)?;
            let request = pending.request.clone();
            *slot = Some(pending);
            Ok(request)
        })
    }
    pub fn draft_status(&self, target: &DraftTarget) -> Result<Option<DraftRequest>, String> {
        self.with_inbox(target, |_, slot| {
            Ok(slot.as_ref().map(|p| p.request.clone()))
        })
    }
    pub fn cancel_draft(
        &self,
        target: &DraftTarget,
        id: &str,
        expected_ready: bool,
    ) -> Result<(), String> {
        self.with_inbox(target, |_, slot| {
            let pending = slot
                .as_ref()
                .filter(|p| p.request.request_id == id)
                .ok_or(UNAVAILABLE)?;
            if pending.draft.is_some() != expected_ready {
                return Err("수신 상태가 바뀌었습니다. 도착한 초안을 확인하세요.".into());
            }
            *slot = None;
            Ok(())
        })
    }
    pub fn preview_draft(&self, target: &DraftTarget, id: &str) -> Result<IncomingDraft, String> {
        self.with_inbox(target, |_, slot| {
            slot.as_ref()
                .filter(|p| p.request.request_id == id)
                .and_then(|p| p.draft.clone())
                .ok_or_else(|| UNAVAILABLE.into())
        })
    }

    #[cfg(unix)]
    pub(crate) fn receive_draft(&self, key: &str, incoming: IncomingDraft) -> Result<(), String> {
        let target = DraftTarget {
            number: incoming.number,
            revision: incoming.revision,
            view_id: incoming.view_id.clone(),
        };
        self.with_inbox(&target, |grant, slot| {
            let pending = slot.as_mut().ok_or(UNAVAILABLE)?;
            if grant.selection.key != key
                || pending.request.request_id != incoming.request_id
                || !matches!(pending.pages, Pages::Complete)
                || pending.draft.is_some()
                || grant.selection.view.as_ref().and_then(|v| v.correction) != incoming.correction
            {
                return Err(UNAVAILABLE.into());
            }
            if pending
                .request
                .document_type
                .is_some_and(|t| t != incoming.document_type)
                || incoming.entries.is_empty()
                || incoming.entries.iter().any(|e| e.sequence.is_none())
            {
                return Err(INVALID.into());
            }
            let snapshot = grant
                .store
                .live_library_snapshot(target.number, Some(target.revision))
                .map_err(|_| UNAVAILABLE)?;
            let body = NoteBody {
                document_type: incoming.document_type,
                title: incoming.title,
                entries: incoming.entries,
                date: String::new(),
                attendees: String::new(),
            };
            body.validate(&snapshot.session).map_err(|_| INVALID)?;
            let draft = IncomingDraft {
                title: body.title,
                entries: body.entries,
                ..incoming
            };
            // Match the desktop import limit (JavaScript UTF-16 code units).
            let encoded = serde_json::to_string(&draft).map_err(|_| INVALID)?;
            if encoded.len() > 2_000_000 && encoded.encode_utf16().count() > 2_000_000 {
                return Err(INVALID.into());
            }
            pending.draft = Some(draft);
            pending.request.ready = true;
            Ok(())
        })
    }
}
