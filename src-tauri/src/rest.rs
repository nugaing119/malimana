use crate::{
    transcript_store::{
        sharing::{Client, ReadError, Selection},
        AgentOptions, AgentView, LibrarySharing, TranscriptStore,
    },
    AppCore, TranslationError, TranslationRequest,
};
use axum::{
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Serialize;
use std::sync::Arc;
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};

#[derive(Clone, Serialize)]
pub struct Access {
    pub url: String,
    pub key: String,
    pub shared_library: Option<LibraryAccess>,
}

#[derive(Clone, Serialize)]
pub struct LibraryAccess {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<AgentView>,
    pub number: i64,
    pub title: String,
    pub revision: i64,
    pub url: String,
    pub key: String,
}

struct Running {
    access: Access,
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

#[derive(Default)]
pub struct Rest {
    running: Option<Running>,
    library: LibrarySharing,
}

impl Rest {
    pub fn library_sharing(&self) -> LibrarySharing {
        self.library.clone()
    }

    pub fn status(&self) -> Option<Access> {
        let running = self.running.as_ref()?;
        let shared_library = self
            .library
            .selection(Client::Rest)
            .map(|selection| library_access(&running.access.url, selection));
        Some(Access {
            shared_library,
            ..running.access.clone()
        })
    }

    pub async fn enable(&mut self, core: Arc<AppCore>) -> Result<Access, String> {
        if let Some(access) = self.status() {
            return Ok(access);
        }
        let socket = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| e.to_string())?;
        let host = socket.local_addr().map_err(|e| e.to_string())?.to_string();
        let access = Access {
            url: format!("http://{host}"),
            key: uuid::Uuid::new_v4().to_string(),
            shared_library: None,
        };
        let expected = (host.clone(), format!("Bearer {}", access.key));
        let library_route = Router::new()
            .route("/v1/library/{number}", get(read_library))
            .layer(middleware::from_fn_with_state(host, require_local_request))
            .with_state(self.library.clone());
        let app = Router::new()
            .route("/v1/translate", post(translate))
            .layer(DefaultBodyLimit::max(24 * 1024))
            .layer(middleware::from_fn_with_state(expected, authorize))
            .with_state(core)
            .merge(library_route);
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(serve_until_disabled(socket, app, stopped));
        self.running = Some(Running {
            access: access.clone(),
            stop,
            task,
        });
        Ok(access)
    }

    pub async fn share_library(
        &mut self,
        store: TranscriptStore,
        number: i64,
        revision: i64,
    ) -> Result<LibraryAccess, String> {
        self.share_library_with(store, number, revision, AgentOptions::default())
            .await
    }

    pub async fn share_library_with(
        &mut self,
        store: TranscriptStore,
        number: i64,
        revision: i64,
        options: AgentOptions,
    ) -> Result<LibraryAccess, String> {
        let running = self
            .running
            .as_ref()
            .ok_or("설정에서 로컬 REST API를 켜 주세요.")?;
        let selected = self
            .library
            .share(
                Client::Rest,
                store,
                number,
                revision,
                uuid::Uuid::new_v4().to_string(),
                options,
            )
            .await?;
        Ok(library_access(&running.access.url, selected))
    }

    pub fn revoke_library(&mut self) {
        self.library.revoke(Client::Rest);
    }

    pub async fn disable(&mut self) {
        if let Some(server) = self.running.take() {
            self.revoke_library();
            let _ = server.stop.send(());
            let _ = server.task.await;
        }
    }
}

fn library_access(base: &str, selected: Selection) -> LibraryAccess {
    LibraryAccess {
        url: format!(
            "{base}/v1/library/{}{}",
            selected.number,
            selected
                .view
                .as_ref()
                .map(|v| format!("?view_id={}", v.id))
                .unwrap_or_default()
        ),
        view: selected.view,
        number: selected.number,
        title: selected.title,
        revision: selected.revision,
        key: selected.key,
    }
}

pub(crate) async fn serve_until_disabled(
    mut socket: impl axum::serve::Listener,
    app: Router,
    mut stopped: oneshot::Receiver<()>,
) {
    use hyper::server::conn::http1;
    use hyper_util::{rt::TokioIo, service::TowerToHyperService};
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = &mut stopped => break,
            _ = connections.join_next(), if !connections.is_empty() => {},
            accepted = socket.accept(), if connections.len() < 32 => {
                let (stream, _) = accepted;
                let service = TowerToHyperService::new(app.clone());
                connections.spawn(async move {
                    let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                });
            }
        }
    }
    drop(socket);
    connections.shutdown().await;
}

async fn authorize(
    State((host, bearer)): State<(String, String)>,
    req: Request,
    next: Next,
) -> Response {
    let headers = req.headers();
    if !local_request(headers, &host) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !has_bearer(headers, &bearer) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(req).await
}

pub(crate) fn local_request(headers: &HeaderMap, host: &str) -> bool {
    headers.get(header::HOST).and_then(|v| v.to_str().ok()) == Some(host)
        && !headers.contains_key(header::ORIGIN)
}

fn has_bearer(headers: &HeaderMap, bearer: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        == Some(bearer)
}

pub(crate) fn bearer_key(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

async fn require_local_request(State(host): State<String>, req: Request, next: Next) -> Response {
    if !local_request(req.headers(), &host) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

async fn read_library(
    State(library): State<LibrarySharing>,
    Path(number): Path<i64>,
    Query(query): Query<crate::transcript_store::agent::CaptionQuery>,
    headers: HeaderMap,
) -> Response {
    let result = tokio::task::spawn_blocking(move || {
        library.read(
            Client::Rest,
            bearer_key(&headers),
            number,
            query,
            |snapshot, _| ([(header::CACHE_CONTROL, "no-store")], Json(snapshot)).into_response(),
        )
    })
    .await;
    match result {
        Ok(Ok(response)) => response,
        Ok(Err(ReadError::InvalidRange)) => StatusCode::BAD_REQUEST.into_response(),
        Ok(Err(ReadError::Unavailable)) => StatusCode::NOT_FOUND.into_response(),
        Ok(Err(ReadError::Unauthorized)) => StatusCode::UNAUTHORIZED.into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn translate(
    State(core): State<Arc<AppCore>>,
    Json(request): Json<TranslationRequest>,
) -> Response {
    match core.translate_rest(request).await {
        Ok(output) => Json(output).into_response(),
        Err(err) => {
            let code = match &err {
                TranslationError::Input => StatusCode::UNPROCESSABLE_ENTITY,
                TranslationError::Busy => StatusCode::TOO_MANY_REQUESTS,
                TranslationError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            };
            (code, Json(serde_json::json!({"error":err.message()}))).into_response()
        }
    }
}
