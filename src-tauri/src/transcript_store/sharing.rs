mod drafts;
use super::{
    agent::{prepare_title, AgentResponse, CaptionQuery, Projection},
    TranscriptStore,
};
use crate::history::HistoryError;
pub use drafts::{DraftApproval, DraftRequest, DraftTarget, IncomingDraft};
use std::sync::{Arc, RwLock};

#[derive(Clone, Copy)]
pub(crate) enum Client {
    Rest,
    Mcp,
}

#[derive(Clone)]
pub(crate) struct Selection {
    pub number: i64,
    pub title: String,
    pub revision: i64,
    pub key: String,
    pub view: Option<super::AgentView>,
    pub draft_request: Option<DraftRequest>,
}

struct Grant {
    inbox: drafts::Inbox,
    selection: Selection,
    store: TranscriptStore,
    view: Option<Projection>,
}

impl Grant {
    fn approve(
        store: TranscriptStore,
        number: i64,
        revision: i64,
        key: String,
        options: super::AgentOptions,
    ) -> Result<Self, String> {
        let mut item = store
            .live_library_item(number, revision)
            .map_err(|err| err.to_string())?;
        let view = Projection::approve(&store, number, revision, options)?;
        prepare_title(&mut item, view.as_ref());
        let selection = Selection {
            draft_request: None,
            number: item.number,
            title: item.title,
            view: view.as_ref().map(|v| v.info.clone()),
            revision: item.revision,
            key,
        };
        Ok(Self {
            inbox: Default::default(),
            selection,
            view,
            store,
        })
    }
    fn active(&self) -> Result<(), HistoryError> {
        let scope = &self.selection;
        match &self.view {
            Some(view) => view.active(&self.store, scope.number, scope.revision),
            None => self
                .store
                .live_library_item(scope.number, scope.revision)
                .map(|_| ()),
        }
    }
}

#[derive(Clone, Default)]
pub struct LibrarySharing(Arc<RwLock<[Option<Arc<Grant>>; 2]>>);

pub(crate) enum ReadError {
    Unavailable,
    Unauthorized,
    Storage,
    InvalidRange,
}

impl LibrarySharing {
    pub(crate) fn selection(&self, client: Client) -> Option<Selection> {
        self.checked_selection(client).ok().flatten()
    }

    pub(crate) fn checked_selection(
        &self,
        client: Client,
    ) -> Result<Option<Selection>, HistoryError> {
        let Some(grant) = self.0.read().unwrap()[client as usize].clone() else {
            return Ok(None);
        };
        match grant.active() {
            Err(HistoryError::Conflict) => return Ok(None),
            other => other?,
        }
        let current = self.0.read().unwrap();
        if !current[client as usize]
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, &grant))
        {
            return Ok(None);
        }
        let mut selection = grant.selection.clone();
        selection.draft_request = grant.inbox.status();
        Ok(Some(selection))
    }

    pub(crate) async fn share(
        &self,
        client: Client,
        store: TranscriptStore,
        number: i64,
        revision: i64,
        key: String,
        options: super::AgentOptions,
    ) -> Result<Selection, String> {
        let scope = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut grants = scope.0.write().unwrap();
            let grant = Grant::approve(store, number, revision, key, options)?;
            let selection = grant.selection.clone();
            grants[client as usize] = Some(Arc::new(grant));
            Ok(selection)
        })
        .await
        .map_err(|_| "보관함 읽기가 중단됐습니다.".to_owned())?
    }

    pub(crate) fn revoke(&self, client: Client) {
        self.0.write().unwrap()[client as usize] = None;
    }

    pub async fn change<T: Send + 'static>(
        &self,
        write: impl FnOnce() -> Result<(T, i64, Option<i64>), HistoryError> + Send + 'static,
    ) -> Result<T, String> {
        let scope = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut grants = scope.0.write().unwrap();
            let (result, number, revision) = write().map_err(|error| error.to_string())?;
            for grant in grants.iter_mut() {
                if grant.as_ref().is_some_and(|grant| {
                    grant.selection.number == number && revision != Some(grant.selection.revision)
                }) {
                    *grant = None;
                }
            }
            Ok(result)
        })
        .await
        .map_err(|_| "보관함 저장 작업이 중단됐습니다.".to_owned())?
    }

    pub(crate) fn read<T>(
        &self,
        client: Client,
        key: Option<&str>,
        number: i64,
        query: CaptionQuery,
        output: impl FnOnce(AgentResponse, Option<String>) -> T,
    ) -> Result<T, ReadError> {
        let grant = self.0.read().unwrap()[client as usize]
            .clone()
            .ok_or(ReadError::Unavailable)?;
        let selection = &grant.selection;
        if key != Some(selection.key.as_str()) {
            return Err(ReadError::Unauthorized);
        }
        if number != selection.number || query.revision.is_some_and(|rev| rev != selection.revision)
        {
            return Err(ReadError::Unavailable);
        }
        if !query.valid() {
            return Err(ReadError::InvalidRange);
        }
        if query.view_id.as_deref() != selection.view.as_ref().map(|v| v.id.as_str()) {
            return Err(ReadError::Unavailable);
        }
        let pending = match client {
            Client::Mcp => grant.inbox.reading(&query),
            Client::Rest => None,
        };
        let snapshot =
            grant
                .store
                .agent_read(number, selection.revision, &query, grant.view.as_ref());
        // A request that overlaps revocation must check the grant again.
        let current = self.0.read().unwrap();
        if !current[client as usize]
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, &grant))
        {
            return Err(ReadError::Unavailable);
        }
        match snapshot {
            Ok(snapshot) => {
                let receipt = pending.and_then(|id| grant.inbox.offer(&id, &snapshot));
                Ok(output(snapshot, receipt))
            }
            Err(HistoryError::Conflict) => Err(ReadError::Unavailable),
            Err(_) => Err(ReadError::Storage),
        }
    }
}
