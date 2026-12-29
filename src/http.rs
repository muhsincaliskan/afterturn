use crate::{
    artifacts::{ArtifactRef, ArtifactSearch, Content, mime_type},
    evidence::{self, Attachment, AttachmentError, AttachmentFormat, AttachmentRef},
    learned::Review,
    mcp::AfterturnMcp,
    memory::{Error, Outcome},
    records::{NoteInput, NoteRef, Records, Search, ShareInput},
    setup,
    sync::{SharedStatus, Status, sync_and_note},
};
use axum::{
    Json, Router,
    extract::{FromRequest, Path, Query, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fmt::Write, path::PathBuf};
use tokio_util::sync::CancellationToken;
use tower_http::services::{ServeDir, ServeFile};

const DASHBOARD_CSP: &str = "default-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; img-src 'self' data:; font-src 'self' data:;";
const SVG_CSP: &str = "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none';";
/// A remembered page may run its own inline scripts, but as a stranger to the
/// dashboard: no shared origin, no network, no forms.
const ARTIFACT_CSP: &str = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; base-uri 'none'; frame-ancestors 'self'; form-action 'none';";
const API_PREFIX: &str = "/api/";
const MCP_PATH: &str = "/mcp";
const DASHBOARD_MISSING: &str =
    "Dashboard not built. Run npm ci and npm run build in web/, then rebuild or restart Afterturn.";
const HTTP_SCHEME: &str = "http://";
const JSON_MEDIA_TYPE: &str = "application/json";
const PROJECT_ID_FIELD: &str = "project_id";

pub fn router(
    records: Records,
    sync: SharedStatus,
    home: Option<PathBuf>,
    dist: Option<PathBuf>,
    port: u16,
    stop: CancellationToken,
) -> Router {
    let server = records.clone();
    let mcp = StreamableHttpService::new(
        move || Ok(AfterturnMcp::new(server.clone())),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default()
            .with_allowed_hosts(local_hosts(port))
            .with_max_request_body_bytes(evidence::MAX_MCP_REQUEST_BYTES)
            .enforce_origin_validation()
            .with_cancellation_token(stop),
    );
    let api = Router::new()
        .route("/today", get(today))
        .route("/search", get(search_everything))
        .route("/projects", get(projects))
        .route("/projects/{project}", get(project))
        .route("/projects/{project}/note", get(note).post(save_note))
        .route("/projects/{project}/history", get(history))
        .route("/projects/{project}/version", get(version))
        .route("/projects/{project}/share", post(share))
        .route("/projects/{project}/learned/{id}", post(review))
        .route("/projects/{project}/note-options", get(note_options))
        .route("/projects/{project}/attachment", get(attachment))
        .route("/projects/{project}/artifacts", get(artifacts))
        .route("/projects/{project}/artifacts/card", get(artifact_card))
        .route("/projects/{project}/artifacts/file", get(artifact_file))
        .route("/projects/{project}/search", get(search))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .with_state(records)
        .merge(
            Router::new()
                .route("/sync", get(sync_status).post(sync_now))
                .route("/setup", get(setup_state))
                .route("/setup/remote", post(connect_remote))
                .with_state(HomeState { root: home, sync }),
        );
    let mut app = Router::new().nest("/api", api).route_service(MCP_PATH, mcp);
    app = match dist {
        Some(dist) if dist.join("index.html").is_file() => {
            let index = ServeFile::new(dist.join("index.html"));
            app.fallback_service(ServeDir::new(dist).not_found_service(index))
        }
        Some(_) => app.fallback(|| async { (StatusCode::SERVICE_UNAVAILABLE, DASHBOARD_MISSING) }),
        None => app.fallback(embedded_dashboard),
    };
    app.layer(middleware::from_fn_with_state(port, local_browser))
}

/// Dashboard files compiled into release builds. Debug builds read `web/dist` from disk.
#[derive(rust_embed::Embed)]
#[folder = "web/dist"]
#[allow_missing = true]
struct Dashboard;

async fn embedded_dashboard(uri: axum::http::Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let Some(file) = Dashboard::get(path)
        .filter(|_| !path.is_empty())
        .or_else(|| Dashboard::get("index.html"))
    else {
        return (StatusCode::SERVICE_UNAVAILABLE, DASHBOARD_MISSING).into_response();
    };
    let mime = file.metadata.mimetype().to_owned();
    ([(header::CONTENT_TYPE, mime)], file.data.into_owned()).into_response()
}

fn local_hosts(port: u16) -> [String; 2] {
    [format!("localhost:{port}"), format!("127.0.0.1:{port}")]
}

async fn local_browser(State(port): State<u16>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let api = path.starts_with(API_PREFIX);
    let write = api && req.method() == Method::POST;
    let host = sole_header(req.headers(), header::HOST);
    let host_allowed = host.is_some_and(|value| local_hosts(port).iter().any(|host| host == value));
    if write {
        if !host_allowed || !same_origin(req.headers(), host) {
            return json_error(
                StatusCode::FORBIDDEN,
                "Changes must come from this Afterturn dashboard origin.",
            );
        }
    } else if !host_allowed || (path != MCP_PATH && foreign_origin(req.headers(), host)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    if api {
        headers.insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(header::HeaderValue::from_static(DASHBOARD_CSP));
    response
}

fn sole_header(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    if values.next().is_some() {
        return None;
    }
    Some(value)
}

fn same_origin(headers: &HeaderMap, host: Option<&str>) -> bool {
    let origin_host =
        sole_header(headers, header::ORIGIN).and_then(|origin| origin.strip_prefix(HTTP_SCHEME));
    host.is_some() && origin_host == host
}

fn foreign_origin(headers: &HeaderMap, host: Option<&str>) -> bool {
    headers.get(header::ORIGIN).is_some() && !same_origin(headers, host)
}

#[derive(Clone)]
struct HomeState {
    root: Option<PathBuf>,
    sync: SharedStatus,
}

impl HomeState {
    fn status(&self) -> Status {
        self.sync
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// Run Git work on the home away from the server's own threads.
    async fn change(
        self,
        work: impl FnOnce(&std::path::Path, &SharedStatus) -> anyhow::Result<()> + Send + 'static,
    ) -> Response {
        let Some(root) = self.root.clone() else {
            return json_error(
                StatusCode::CONFLICT,
                "This vault is not in an Afterturn home, so it does not sync.",
            );
        };
        let status = self.sync.clone();
        match tokio::task::spawn_blocking(move || work(&root, &status)).await {
            Ok(Ok(())) => Json(self.status()).into_response(),
            Ok(Err(error)) => json_error(StatusCode::CONFLICT, format!("{error:#}")),
            Err(_) => json_error(StatusCode::INTERNAL_SERVER_ERROR, "The sync stopped."),
        }
    }
}

async fn sync_status(State(state): State<HomeState>) -> impl IntoResponse {
    Json(state.status())
}

async fn sync_now(State(state): State<HomeState>) -> Response {
    state
        .change(|root, status| sync_and_note(root, status).map(|_| ()))
        .await
}

async fn setup_state(State(state): State<HomeState>) -> Response {
    match tokio::task::spawn_blocking(move || setup::state(state.root.as_deref())).await {
        Ok(setup) => Json(setup).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(Deserialize)]
struct RemoteInput {
    url: String,
}

async fn connect_remote(
    State(state): State<HomeState>,
    Json(input): Json<RemoteInput>,
) -> Response {
    state
        .change(move |root, status| setup::connect(root, &input.url, status))
        .await
}

async fn projects(State(state): State<Records>) -> impl IntoResponse {
    Json(json!({"projects": state.projects()}))
}

async fn today(State(state): State<Records>) -> Response {
    response(state.today().await)
}

async fn project(State(state): State<Records>, Path(project): Path<String>) -> Response {
    response(state.view(&project).await)
}

#[derive(Deserialize)]
struct NoteQuery {
    path: String,
}

async fn note(
    State(state): State<Records>,
    Path(project_id): Path<String>,
    Query(query): Query<NoteQuery>,
) -> Response {
    response(
        state
            .read(NoteRef {
                project_id,
                path: query.path,
            })
            .await,
    )
}

async fn history(
    State(state): State<Records>,
    Path(project_id): Path<String>,
    Query(query): Query<NoteQuery>,
) -> Response {
    let path = query.path;
    response(state.history(NoteRef { project_id, path }).await)
}

#[derive(Deserialize)]
struct VersionQuery {
    path: String,
    commit: String,
}

async fn version(
    State(state): State<Records>,
    Path(project_id): Path<String>,
    Query(VersionQuery { path, commit }): Query<VersionQuery>,
) -> Response {
    response(state.version(NoteRef { project_id, path }, commit).await)
}

async fn save_note(
    State(state): State<Records>,
    Path(project_id): Path<String>,
    request: Request,
) -> Response {
    if !accepts_json(request.headers()) {
        return json_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Send the note as application/json.",
        );
    }
    let Json(payload) = match Json::<Value>::from_request(request, &state).await {
        Ok(payload) => payload,
        Err(error) => return json_error(error.status(), error.body_text()),
    };
    let input = match dashboard_note_input(project_id, payload) {
        Ok(input) => input,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, error),
    };
    response(state.save(input).await)
}

#[derive(Deserialize)]
struct ReviewInput {
    action: Review,
}

async fn review(
    State(state): State<Records>,
    Path((project, id)): Path<(String, String)>,
    Json(input): Json<ReviewInput>,
) -> Response {
    response(state.review(&project, &id, input.action))
}

fn accepts_json(headers: &HeaderMap) -> bool {
    sole_header(headers, header::CONTENT_TYPE)
        .and_then(|value| value.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case(JSON_MEDIA_TYPE))
}

fn dashboard_note_input(project_id: String, payload: Value) -> Outcome<NoteInput> {
    let Value::Object(mut fields) = payload else {
        return Err(Error::Invalid(
            "Send a JSON object containing the note.".into(),
        ));
    };
    if fields.contains_key(PROJECT_ID_FIELD) {
        return Err(Error::Invalid(
            "The project comes from the URL. Omit project_id from the note.".into(),
        ));
    }
    fields.insert(PROJECT_ID_FIELD.into(), Value::String(project_id));
    serde_json::from_value(Value::Object(fields))
        .map_err(|error| Error::Invalid(format!("Invalid note fields: {error}")))
}

async fn note_options(State(state): State<Records>, Path(project_id): Path<String>) -> Response {
    response(
        state
            .list_notes(&project_id)
            .await
            .map(|notes| json!({"notes": notes})),
    )
}

#[derive(Deserialize)]
struct AttachmentQuery {
    path: String,
    note_path: Option<String>,
}

async fn attachment(
    State(state): State<Records>,
    Path(project_id): Path<String>,
    Query(query): Query<AttachmentQuery>,
) -> Response {
    let input = AttachmentRef {
        project_id,
        path: query.path,
        note_path: query.note_path,
    };
    match evidence::read(state.vault, input).await {
        Ok(attachment) => attachment_response(attachment),
        Err(error) => {
            let status = match error {
                AttachmentError::Invalid(_) => StatusCode::BAD_REQUEST,
                AttachmentError::Missing | AttachmentError::UnknownProject => StatusCode::NOT_FOUND,
                AttachmentError::Exists => StatusCode::CONFLICT,
                AttachmentError::Unavailable => StatusCode::INTERNAL_SERVER_ERROR,
            };
            json_error(status, error)
        }
    }
}

fn attachment_response(attachment: Attachment) -> Response {
    let mut headers = header::HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static(attachment.format.mime_type()),
    );
    headers.insert(
        header::HeaderName::from_static("cross-origin-resource-policy"),
        header::HeaderValue::from_static("same-origin"),
    );
    match attachment.format {
        AttachmentFormat::Svg => {
            headers.insert(
                header::CONTENT_SECURITY_POLICY,
                header::HeaderValue::from_static(SVG_CSP),
            );
        }
        AttachmentFormat::Drawio => {
            headers.insert(
                header::CONTENT_DISPOSITION,
                download_filename(attachment.file_name()),
            );
        }
        _ => {}
    }
    (headers, attachment.bytes).into_response()
}

#[derive(Deserialize)]
struct ArtifactQuery {
    #[serde(default)]
    q: String,
}

async fn artifacts(
    State(state): State<Records>,
    Path(project_id): Path<String>,
    Query(query): Query<ArtifactQuery>,
) -> Response {
    let search = ArtifactSearch {
        project_id,
        query: query.q,
    };
    response(
        state
            .find_artifacts(search)
            .await
            .map(|artifacts| json!({"artifacts": artifacts})),
    )
}

async fn artifact_card(
    State(state): State<Records>,
    Path(project_id): Path<String>,
    Query(query): Query<NoteQuery>,
) -> Response {
    let card = ArtifactRef {
        project_id,
        path: query.path,
        content: false,
    };
    response(state.read_artifact(card).await.map(|(card, _)| card))
}

async fn artifact_file(
    State(state): State<Records>,
    Path(project_id): Path<String>,
    Query(query): Query<NoteQuery>,
) -> Response {
    match state.artifact_file(project_id, query.path).await {
        Ok(content) => artifact_response(content),
        Err(error) => response(Err::<(), _>(error)),
    }
}

/// Pictures, pages and text are shown. Everything else is a download.
fn artifact_response(content: Content) -> Response {
    let mime = mime_type(&content.name);
    let shown = mime.starts_with("image/") || mime.starts_with("text/");
    let text = mime.starts_with("text/") && std::str::from_utf8(&content.bytes).is_ok();
    let kind = match mime {
        "text/html" if text => "text/html; charset=utf-8",
        _ if text => "text/plain; charset=utf-8",
        _ => mime,
    };
    let mut headers = HeaderMap::new();
    let mut set = |name, value| headers.insert(name, header::HeaderValue::from_static(value));
    set(header::CONTENT_TYPE, kind);
    set(header::CONTENT_SECURITY_POLICY, ARTIFACT_CSP);
    set(
        header::HeaderName::from_static("cross-origin-resource-policy"),
        "same-origin",
    );
    if !shown {
        let name = content.name.rsplit('/').next().unwrap_or("file");
        headers.insert(header::CONTENT_DISPOSITION, download_filename(name));
    }
    (headers, content.bytes).into_response()
}

fn download_filename(name: &str) -> header::HeaderValue {
    let fallback: String = name
        .chars()
        .map(|ch| match ch {
            ' '..='~' if !matches!(ch, '"' | '\\') => ch,
            _ => '_',
        })
        .collect();
    let mut value = format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''");
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            value.push(char::from(byte));
        } else {
            write!(value, "%{byte:02X}").expect("writing to a string cannot fail");
        }
    }
    header::HeaderValue::from_str(&value).expect("ASCII attachment disposition")
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search_everything(
    State(state): State<Records>,
    Query(query): Query<SearchQuery>,
) -> Response {
    response(
        state
            .search_everything(&query.q)
            .map(|notes| json!({"notes": notes})),
    )
}

async fn share(
    State(state): State<Records>,
    Path(project): Path<String>,
    Json(input): Json<ShareInput>,
) -> Response {
    response(state.share(&project, input))
}

async fn search(
    State(state): State<Records>,
    Path(project_id): Path<String>,
    Query(query): Query<SearchQuery>,
) -> Response {
    response(
        state
            .search(Search {
                project_id: Some(project_id),
                query: query.q,
                files: Vec::new(),
            })
            .await
            .map(|notes| json!({"notes": notes})),
    )
}

fn response<T: Serialize>(outcome: Outcome<T>) -> Response {
    match outcome {
        Ok(body) => Json(body).into_response(),
        Err(error) => {
            let status = match error {
                Error::Invalid(_) => StatusCode::BAD_REQUEST,
                Error::Missing(_) => StatusCode::NOT_FOUND,
                Error::Conflict => StatusCode::CONFLICT,
                Error::Unavailable => StatusCode::INTERNAL_SERVER_ERROR,
            };
            json_error(status, error)
        }
    }
}

fn json_error(status: StatusCode, error: impl std::fmt::Display) -> Response {
    (status, Json(json!({"error": error.to_string()}))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashboard_writes_require_one_exact_http_origin() {
        let mut headers = HeaderMap::new();
        let host = Some("127.0.0.1:8765");
        assert!(!same_origin(&headers, host));
        for foreign in [
            "null",
            "https://127.0.0.1:8765",
            "http://localhost:8765",
            "http://127.0.0.1:8764",
            "http://127.0.0.1:8765/",
        ] {
            headers.insert(header::ORIGIN, foreign.parse().unwrap());
            assert!(!same_origin(&headers, host), "{foreign}");
        }
        headers.insert(
            header::ORIGIN,
            header::HeaderValue::from_static("http://127.0.0.1:8765"),
        );
        assert!(same_origin(&headers, host));
        headers.append(
            header::ORIGIN,
            header::HeaderValue::from_static("http://127.0.0.1:8765"),
        );
        assert!(!same_origin(&headers, host));
    }

    #[test]
    fn dashboard_note_media_type_is_not_a_form_or_vendor_json() {
        let mut headers = HeaderMap::new();
        assert!(!accepts_json(&headers));
        for media_type in [
            "text/plain",
            "application/x-www-form-urlencoded",
            "multipart/form-data; boundary=x",
            "application/problem+json",
        ] {
            headers.insert(header::CONTENT_TYPE, media_type.parse().unwrap());
            assert!(!accepts_json(&headers), "{media_type}");
        }
        headers.insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/json; charset=utf-8"),
        );
        assert!(accepts_json(&headers));
        headers.append(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/json"),
        );
        assert!(!accepts_json(&headers));
    }

    #[test]
    fn dashboard_note_input_uses_only_the_url_project() {
        let payload = json!({
            "kind": "note",
            "title": "Example",
            "markdown": "Original text.",
            "path": "notes/example.md",
            "revision": "expected"
        });
        let scoped = dashboard_note_input("owner".into(), payload.clone()).unwrap();
        assert_eq!(scoped.project_id, "owner");
        assert_eq!(scoped.path.as_deref(), Some("notes/example.md"));
        assert_eq!(scoped.revision.as_deref(), Some("expected"));
        for explicit_project in [json!("owner"), json!("other"), Value::Null] {
            let mut body = payload.clone();
            body[PROJECT_ID_FIELD] = explicit_project;
            let error = dashboard_note_input("owner".into(), body).unwrap_err();
            assert!(error.to_string().contains("comes from the URL"), "{error}");
        }
        let mut unknown_field = payload;
        unknown_field["unrecognized"] = json!(true);
        assert!(dashboard_note_input("owner".into(), unknown_field).is_err());
        assert!(dashboard_note_input("owner".into(), json!([])).is_err());
    }

    #[test]
    fn drawio_download_uses_a_safe_fallback_and_original_utf8_filename() {
        let header = download_filename("Örnek \"diagram\".drawio");
        assert_eq!(
            header.to_str().unwrap(),
            "attachment; filename=\"_rnek _diagram_.drawio\"; filename*=UTF-8''%C3%96rnek%20%22diagram%22.drawio"
        );
    }
}
