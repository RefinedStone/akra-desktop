use crate::application::port::inbound::planning_admin_port::PlanningAdminMutationRefusal;
use crate::domain::planning::validate_planning_draft_name;
use askama::Template;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rand::RngCore;

use super::security::constant_time_token_eq;

// browser page와 JSON mutation이 함께 쓰는 double-submit token cookie 이름이다.
const CSRF_COOKIE_NAME: &str = "akra_admin_csrf";

// caller가 URI escaping을 기억한다고 믿지 않고, operator notice를 담은 redirect target을 여기서 조립한다.
pub(super) fn notice_location(path: &str, notice: &str) -> String {
    format!("{path}?notice={}", encode_uri_component(notice))
}

// notice에는 path, 공백, service error text가 들어갈 수 있으므로 conservative component escaping을 적용한다.
pub(super) fn encode_uri_component(value: &str) -> String {
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}

/*
 * local admin session에 CSRF token이 있는지 보장하고, template/JSON bootstrap이 쓸 값을 반환한다.
 * admin API에는 server-side session store가 없으므로 page와 JSON handler 모두 per-form server state 대신
 * 같은 cookie-backed double-submit token을 사용한다.
 */
pub(super) fn ensure_csrf_cookie(jar: CookieJar) -> (CookieJar, String) {
    if let Some(existing) = jar
        .get(CSRF_COOKIE_NAME)
        .map(|cookie| cookie.value().to_string())
    {
        return (jar, existing);
    }

    let token = new_csrf_token();
    let cookie = Cookie::build((CSRF_COOKIE_NAME, token.clone()))
        .path("/")
        .same_site(SameSite::Strict)
        // JSON client가 cookie 값을 x-csrf-token으로 mirror해야 하므로 JavaScript가 읽을 수 있어야 한다.
        .http_only(false)
        .build();
    (jar.add(cookie), token)
}

// classic HTML form mutation을 shared cookie 값과 비교해 검증한다.
pub(super) fn verify_form_csrf(
    jar: &CookieJar,
    token: &str,
) -> std::result::Result<(), StatusCode> {
    let cookie_value = jar
        .get(CSRF_COOKIE_NAME)
        .map(|cookie| cookie.value().to_string())
        .ok_or(StatusCode::FORBIDDEN)?;
    if constant_time_token_eq(&cookie_value, token) {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

// cookie token을 x-csrf-token header로 반사하는 JSON mutation을 검증한다.
pub(super) fn verify_header_csrf(
    jar: &CookieJar,
    headers: &HeaderMap,
) -> std::result::Result<(), StatusCode> {
    let cookie_value = jar
        .get(CSRF_COOKIE_NAME)
        .map(|cookie| cookie.value().to_string())
        .ok_or(StatusCode::FORBIDDEN)?;
    // missing, non-UTF8, mismatch header 값은 모두 forbidden으로 접어 실패 세부를 노출하지 않는다.
    let header_value = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::FORBIDDEN)?;
    if constant_time_token_eq(&cookie_value, header_value) {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

pub(super) fn verify_draft_name_path(draft_name: &str) -> std::result::Result<(), StatusCode> {
    validate_planning_draft_name(draft_name).map_err(|_| StatusCode::BAD_REQUEST)
}

// cookie, hidden form field, request header를 통해 echo해도 되는 opaque token을 만든다.
fn new_csrf_token() -> String {
    let mut bytes = [0_u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

// full admin page를 render하고, 새로 발급된 CSRF cookie 같은 CookieJar mutation을 함께 전달한다.
pub(super) fn render_html<T: Template>(
    jar: CookieJar,
    template: T,
) -> std::result::Result<Response, StatusCode> {
    let body = template.render().map_err(internal_server_error)?;
    Ok((jar, Html(body)).into_response())
}

// 공통 inbound error adapter다. 자세한 diagnostic은 server-side에 남기고 외부에는 500 response만 노출한다.
pub(super) fn internal_server_error(error: impl Into<anyhow::Error>) -> StatusCode {
    eprintln!("admin server error: {:#}", error.into());
    StatusCode::INTERNAL_SERVER_ERROR
}

/*
 * planning 변경의 오류를 사용자에게 보이는 답으로 바꾼다 (plan 18 K4-9d). 거절(낡은 화면에서 낸 변경, 잠긴
 * planning)은 실패가 아니다: 아무것도 바뀌지 않았고 다시 읽거나 조금 뒤에 다시 하면 된다. 그래서 409 와 이유
 * 코드와 글이다. 그 밖의 실패는 500 이고 원인의 글을 싣는다. 이 서버는 사용자의 로컬 프로세스이다.
 */
pub(super) struct AdminMutationFailure {
    pub(super) status: StatusCode,
    pub(super) reason: Option<&'static str>,
    pub(super) message: String,
}

impl AdminMutationFailure {
    pub(super) fn from_error(error: anyhow::Error) -> Self {
        match PlanningAdminMutationRefusal::find_in(&error) {
            Some(refusal) => Self {
                status: StatusCode::CONFLICT,
                reason: Some(refusal.reason.name()),
                message: refusal.message,
            },
            None => {
                eprintln!("admin server error: {error:#}");
                Self {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    reason: None,
                    message: format!("{error:#}"),
                }
            }
        }
    }
}

// JSON API 의 답이다: `{ "reason": "<이유 코드>", "message": "<글>" }`. 실패에는 `reason` 이 없다.
impl IntoResponse for AdminMutationFailure {
    fn into_response(self) -> Response {
        let mut body = serde_json::json!({ "message": self.message });
        if let Some(reason) = self.reason {
            body["reason"] = reason.into();
        }
        (self.status, axum::Json(body)).into_response()
    }
}
