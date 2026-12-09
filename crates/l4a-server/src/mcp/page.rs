use super::config::{Policy, Quota};
use axum::{
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use url::Url;

const STYLESHEET: &str = include_str!("oauth.css");

const ICON_BRAND: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="6" rx="2"/><rect x="3" y="14" width="18" height="6" rx="2"/><path d="M7 7h.01M7 17h.01M11 7h6M11 17h6"/></svg>"#;
const ICON_CHECK: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 6 9 17l-5-5"/></svg>"#;
const ICON_LOCK: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="4" y="11" width="16" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/></svg>"#;
const ICON_KEY: &str = r#"<svg class="input-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="7.5" cy="15.5" r="4.5"/><path d="m21 2-9.6 9.6"/><path d="m15.5 7.5 3 3L22 7l-3-3"/></svg>"#;
const ICON_GLOBE: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M3.6 9h16.8M3.6 15h16.8"/><path d="M11.5 3a15 15 0 0 0 0 18M12.5 3a15 15 0 0 1 0 18"/></svg>"#;
const ICON_ALERT: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 8v4"/><path d="M12 16h.01"/></svg>"#;
const ICON_DENIED: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="m15 9-6 6M9 9l6 6"/></svg>"#;
const ICON_ARROW_RIGHT: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h14"/><path d="m13 6 6 6-6 6"/></svg>"#;
const ICON_SHIELD: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3 5 6v6c0 4.5 3 7.8 7 9 4-1.2 7-4.5 7-9V6l-7-3Z"/><path d="m9 12 2 2 4-4"/></svg>"#;

pub(super) struct ConsentView<'a> {
    pub origin: &'a str,
    pub server_name: &'a str,
    pub client_id: &'a str,
    pub client_display_name: Option<&'a str>,
    pub is_dynamic_client: bool,
    pub redirect_uri: &'a str,
    pub scope: &'a str,
    pub form_id: &'a str,
    pub authorize_action: &'a str,
    pub public_policy: Option<&'a Policy>,
    pub allow_dedicated_token: bool,
    pub error_message: Option<&'a str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CallbackOutcome {
    ApprovedPublic,
    ApprovedDedicated,
    Denied,
}

pub(super) struct CallbackView<'a> {
    pub origin: &'a str,
    pub server_name: &'a str,
    pub client_id: &'a str,
    pub client_display_name: Option<&'a str>,
    pub callback_url: &'a Url,
    pub outcome: CallbackOutcome,
}

pub(super) struct ErrorView<'a> {
    pub origin: &'a str,
    pub server_name: &'a str,
    pub code: &'a str,
    pub title: &'a str,
    pub message: &'a str,
    pub retry_after_secs: Option<u64>,
}

fn stylesheet() -> &'static str {
    static NORMALIZED: OnceLock<String> = OnceLock::new();
    if STYLESHEET.contains('\r') {
        NORMALIZED
            .get_or_init(|| STYLESHEET.replace("\r\n", "\n").replace('\r', "\n"))
            .as_str()
    } else {
        STYLESHEET
    }
}

fn style_src_hash() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| {
        let digest = Sha256::digest(stylesheet().as_bytes());
        format!("'sha256-{}'", STANDARD.encode(digest))
    })
}

fn consent_csp() -> &'static str {
    static CSP: OnceLock<String> = OnceLock::new();
    CSP.get_or_init(|| {
        format!(
            "default-src 'none'; style-src {}; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
            style_src_hash()
        )
    })
}

fn terminal_csp() -> &'static str {
    static CSP: OnceLock<String> = OnceLock::new();
    CSP.get_or_init(|| {
        format!(
            "default-src 'none'; style-src {}; form-action 'none'; frame-ancestors 'none'; base-uri 'none'",
            style_src_hash()
        )
    })
}

pub(super) fn escape_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn format_origin_host(origin: &str) -> String {
    Url::parse(origin)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?;
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            })
        })
        .unwrap_or_else(|| origin.to_owned())
}

fn format_url_target(url: &Url) -> String {
    let mut target = format!("{}://", url.scheme());
    if let Some(host) = url.host_str() {
        target.push_str(host);
    }
    if let Some(port) = url.port() {
        target.push(':');
        target.push_str(&port.to_string());
    }
    target.push_str(url.path());
    target
}

fn format_redirect_display(raw: &str) -> String {
    Url::parse(raw)
        .map(|url| format_url_target(&url))
        .unwrap_or_else(|_| raw.to_owned())
}

fn format_window(window_secs: u32) -> String {
    if window_secs == 60 {
        "每分钟".to_owned()
    } else if window_secs == 3600 {
        "每小时".to_owned()
    } else if window_secs.is_multiple_of(3600) {
        format!("每 {} 小时", window_secs / 3600)
    } else if window_secs.is_multiple_of(60) {
        format!("每 {} 分钟", window_secs / 60)
    } else {
        format!("每 {window_secs} 秒")
    }
}

fn format_quotas(quotas: &[Quota]) -> String {
    let mut sorted = quotas.to_vec();
    sorted.sort_by_key(|quota| quota.window_secs);
    sorted
        .into_iter()
        .map(|quota| format!("{} {} 次", format_window(quota.window_secs), quota.limit))
        .collect::<Vec<_>>()
        .join(" / ")
}

fn render_brand_bar(origin: &str, server_name: &str) -> String {
    let host = escape_html(&format_origin_host(origin));
    let brand = escape_html(server_name);
    format!(
        r#"<header class="brand-bar"><div class="brand"><div class="brand-mark">{ICON_BRAND}</div><div class="brand-copy"><span class="brand-name">{brand}</span><span class="brand-sub">MCP OAuth 授权服务</span></div></div><span class="origin-host mono" title="{host}">{host}</span></header>"#
    )
}

fn format_client_label(
    client_id: &str,
    display_name: Option<&str>,
    is_dynamic_client: bool,
) -> String {
    let escaped_id = escape_html(client_id);
    let badge = if is_dynamic_client {
        r#" <code class="scope-code">动态注册</code>"#
    } else {
        ""
    };
    match display_name
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != client_id)
    {
        Some(name) => {
            let escaped_name = escape_html(name);
            format!(r#"{escaped_name} <code class="inline-code mono">{escaped_id}</code>{badge}"#)
        }
        None => format!(r#"<span class="mono">{escaped_id}</span>{badge}"#),
    }
}

fn wrap_document(
    title: &str,
    description: &str,
    card_class: &str,
    content: &str,
    footer: &str,
) -> String {
    let title = escape_html(title);
    let description = escape_html(description);
    let footer = escape_html(footer);
    let css = stylesheet();
    format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="color-scheme" content="dark light"><meta name="description" content="{description}"><title>{title}</title><style>{css}</style></head><body><div class="shell"><main class="{card_class}">{content}</main><p class="footnote">{ICON_SHIELD}<span>{footer}</span></p></div></body></html>"#
    )
}

pub(super) fn render_consent_html(view: &ConsentView<'_>) -> String {
    let brand_bar = render_brand_bar(view.origin, view.server_name);
    let client_html = format_client_label(
        view.client_id,
        view.client_display_name,
        view.is_dynamic_client,
    );
    let redirect_display = escape_html(&format_redirect_display(view.redirect_uri));
    let redirect_full = escape_html(view.redirect_uri);
    let scope = escape_html(view.scope);
    let form_id = escape_html(view.form_id);
    let action = escape_html(view.authorize_action);

    let alert_html = match view.error_message {
        Some(message) => format!(
            r#"<div class="alert alert-danger" role="alert">{ICON_ALERT}<span>{}</span></div>"#,
            escape_html(message)
        ),
        None => String::new(),
    };

    let token_section = if view.allow_dedicated_token {
        format!(
            r#"<div class="auth-group"><div class="field"><div class="field-head"><label class="field-label" for="mcp-token">专用 Token</label><span class="field-hint">高配额 · 支持已启用的扩展能力</span></div><div class="input-wrap">{ICON_KEY}<input id="mcp-token" class="input" name="token" type="password" autocomplete="off" spellcheck="false" placeholder="输入管理员分发的专用 Token"></div></div><button type="submit" class="btn btn-primary" name="action" value="token">{ICON_SHIELD}<span>使用专用 Token 授权</span></button></div>"#
        )
    } else {
        String::new()
    };

    let divider_html = if view.allow_dedicated_token && view.public_policy.is_some() {
        r#"<div class="divider" role="separator"><span>或</span></div>"#
    } else {
        ""
    };

    let public_section = match view.public_policy {
        Some(policy) => {
            let btn_class = if view.allow_dedicated_token {
                "btn btn-secondary"
            } else {
                "btn btn-primary"
            };
            let quota_text = escape_html(&format_quotas(&policy.quotas));
            let max_results = policy.max_results;
            format!(
                r#"<div class="auth-group"><button type="submit" class="{btn_class}" name="action" value="public">{ICON_GLOBE}<span>以 Public 身份授权</span></button><p class="option-note">免密公开只读 · {quota_text} · 单页最多 {max_results} 条</p></div>"#
            )
        }
        None => String::new(),
    };

    let content = format!(
        r#"{brand_bar}<div class="hero"><h1 class="title">授权 MCP 客户端访问</h1><p class="lead">确认后将向该客户端签发只读凭证，用于检索创意工坊目录。</p></div>{alert_html}<section class="well" aria-label="授权详情"><dl class="meta-list"><dt>客户端</dt><dd>{client_html}</dd><dt>回调目标</dt><dd class="mono" title="{redirect_full}">{redirect_display}</dd><dt>权限范围</dt><dd><code class="scope-code mono">{scope}</code></dd></dl><hr class="well-sep"><ul class="perm-list"><li class="perm-item perm-allow">{ICON_CHECK}<span>检索公开《求生之路 2》创意工坊目录与合集</span></li><li class="perm-item perm-allow">{ICON_CHECK}<span>读取已收录模组的元数据与条目详情</span></li><li class="perm-item perm-guard">{ICON_LOCK}<span>仅限只读工具，不含管理控制台或写入权限</span></li></ul></section><form class="auth-form" method="post" action="{action}"><input type="hidden" name="form_id" value="{form_id}">{token_section}{divider_html}{public_section}<div class="cancel-row"><button type="submit" class="btn btn-ghost" name="action" value="deny">取消授权</button></div></form>"#
    );

    let title = format!("MCP 授权 · {}", view.server_name);
    wrap_document(
        &title,
        "授权 MCP 客户端只读访问 Left4Addons Catalog 工坊目录。",
        "card",
        &content,
        "OAuth 2.0 + PKCE S256 · 本次会话 5 分钟内有效",
    )
}

pub(super) fn consent_response(
    status: StatusCode,
    set_cookie: Option<String>,
    view: &ConsentView<'_>,
) -> Response {
    let mut response = (
        status,
        [
            (header::CONTENT_SECURITY_POLICY, consent_csp()),
            // Preserve the browser's Origin on a same-origin consent POST.
            (header::REFERRER_POLICY, "same-origin"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Html(render_consent_html(view)),
    )
        .into_response();
    if let Some(cookie) = set_cookie {
        if let Ok(value) = header::HeaderValue::from_str(&cookie) {
            response.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
    response
}

pub(super) fn render_callback_html(view: &CallbackView<'_>) -> String {
    let brand_bar = render_brand_bar(view.origin, view.server_name);
    let client_label = escape_html(
        view.client_display_name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(view.client_id),
    );
    let redirect_target = escape_html(&format_url_target(view.callback_url));
    let href = escape_html(view.callback_url.as_str());

    let (page_title, icon_class, icon_svg, heading, lead, identity_label, cta_class, note) =
        match view.outcome {
            CallbackOutcome::ApprovedPublic => (
                format!("授权已确认 · {}", view.server_name),
                "status-icon status-icon-success",
                ICON_CHECK,
                "授权已确认",
                format!(
                    r#"已为客户端 <code class="inline-code mono">{client_label}</code> 签发只读授权码，请点击下方按钮返回客户端完成连接。"#
                ),
                "Public 公开只读",
                "btn btn-primary",
                "授权码有效期 2 分钟且仅可使用一次，返回客户端后可关闭此页面。",
            ),
            CallbackOutcome::ApprovedDedicated => (
                format!("授权已确认 · {}", view.server_name),
                "status-icon status-icon-success",
                ICON_CHECK,
                "授权已确认",
                format!(
                    r#"已验证专用 Token 并为客户端 <code class="inline-code mono">{client_label}</code> 签发授权码，请点击下方按钮返回客户端完成连接。"#
                ),
                "专用 Token 凭证",
                "btn btn-primary",
                "授权码有效期 2 分钟且仅可使用一次，返回客户端后可关闭此页面。",
            ),
            CallbackOutcome::Denied => (
                format!("已取消授权 · {}", view.server_name),
                "status-icon status-icon-warning",
                ICON_DENIED,
                "已取消授权",
                format!(
                    r#"已拒绝客户端 <code class="inline-code mono">{client_label}</code> 的本次访问请求，请点击下方按钮返回客户端同步状态。"#
                ),
                "未授权（已取消）",
                "btn btn-secondary",
                "本次未签发任何访问令牌，返回客户端后可安全关闭此页面。",
            ),
        };

    // Keep `id="callback" href="{href}"` adjacent to preserve client/test anchor parsing.
    let content = format!(
        r#"{brand_bar}<div class="hero"><div class="status-row"><div class="{icon_class}">{icon_svg}</div><h1 class="title">{heading}</h1></div><p class="lead">{lead}</p></div><section class="well" aria-label="回调详情"><dl class="meta-list"><dt>授权状态</dt><dd>{identity_label}</dd><dt>返回目标</dt><dd class="mono">{redirect_target}</dd></dl></section><div class="auth-group"><a class="{cta_class}" id="callback" href="{href}"><span>继续返回客户端</span>{ICON_ARROW_RIGHT}</a><p class="option-note">{note}</p></div>"#
    );

    wrap_document(
        &page_title,
        "点击继续返回 MCP 客户端完成 OAuth 回调。",
        "card card-compact",
        &content,
        "Referrer-Policy: no-referrer · 仅向已登记回调返回",
    )
}

// Chrome applies the consent page's form-action policy to POST redirects.
pub(super) fn callback_response(view: &CallbackView<'_>) -> Response {
    (
        [
            (header::REFERRER_POLICY, "no-referrer"),
            (header::CONTENT_SECURITY_POLICY, terminal_csp()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Html(render_callback_html(view)),
    )
        .into_response()
}

pub(super) fn render_error_html(view: &ErrorView<'_>) -> String {
    let brand_bar = render_brand_bar(view.origin, view.server_name);
    let title = escape_html(view.title);
    let message = escape_html(view.message);
    let code = escape_html(view.code);
    let retry_note = match view.retry_after_secs {
        Some(secs) => format!(r#"<p class="option-note">请约 {secs} 秒后重试。</p>"#),
        None => String::new(),
    };

    let content = format!(
        r#"{brand_bar}<div class="hero"><div class="status-row"><div class="status-icon status-icon-danger">{ICON_ALERT}</div><h1 class="title">{title}</h1></div><p class="lead">{message}</p></div><section class="well" aria-label="错误详情"><div class="code-row"><span>错误代码</span><code class="error-code mono">{code}</code></div></section>{retry_note}<p class="option-note">请关闭此页面，并在您的 MCP 客户端中重新发起连接。</p>"#
    );

    wrap_document(
        &format!("{} · {}", view.title, view.server_name),
        "Left4Addons Catalog MCP OAuth 授权错误提示。",
        "card card-compact",
        &content,
        &format!("{} MCP OAuth", view.server_name),
    )
}

pub(super) fn error_response(status: StatusCode, view: &ErrorView<'_>) -> Response {
    let mut response = (
        status,
        [
            (header::REFERRER_POLICY, "no-referrer"),
            (header::CONTENT_SECURITY_POLICY, terminal_csp()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Html(render_error_html(view)),
    )
        .into_response();
    if let Some(secs) = view.retry_after_secs {
        if let Ok(value) = header::HeaderValue::from_str(&secs.to_string()) {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::config::PublicConfig;

    #[test]
    fn stylesheet_has_no_crlf_and_matches_csp_sha256_hash() {
        assert!(!STYLESHEET.contains('\r'));
        let expected = format!(
            "'sha256-{}'",
            STANDARD.encode(Sha256::digest(STYLESHEET.as_bytes()))
        );
        assert_eq!(style_src_hash(), expected);
        assert!(consent_csp().contains(&expected));
        assert!(consent_csp().contains("form-action 'self'"));
        assert!(terminal_csp().contains(&expected));
        assert!(terminal_csp().contains("form-action 'none'"));
    }

    #[test]
    fn consent_page_preserves_contracts_and_escapes_untrusted_text() {
        let policy = PublicConfig::default().policy();
        let html = render_consent_html(&ConsentView {
            origin: "https://catalog.example.test:8443",
            server_name: "Left4Addons Catalog",
            client_id: r#"client<"test">&'1'"#,
            client_display_name: None,
            is_dynamic_client: false,
            redirect_uri: "http://127.0.0.1:51687/callback",
            scope: "catalog:read",
            form_id: "form_abc_123",
            authorize_action: "/mcp/oauth/authorize",
            public_policy: Some(&policy),
            allow_dedicated_token: true,
            error_message: Some("专用 Token <无效>"),
        });

        assert!(html.contains(r#"name="form_id" value="form_abc_123""#));
        assert!(html.contains(r#"name="token""#));
        assert!(html.contains(r#"value="token""#));
        assert!(html.contains(r#"value="public""#));
        assert!(html.contains(r#"value="deny""#));
        assert!(html.contains(r#"client&lt;&quot;test&quot;&gt;&amp;&#39;1&#39;"#));
        assert!(html.contains(r#"专用 Token &lt;无效&gt;"#));
        assert!(!html.contains(r#"client<"test">"#));
        assert!(!html.contains("style=\""));
        assert!(html.contains("每分钟 10 次 / 每 5 分钟 30 次"));
    }

    #[test]
    fn callback_page_preserves_callback_anchor_and_hides_code_in_summary() {
        let url = Url::parse(
            "http://127.0.0.1:51687/callback?code=secret_code_123&iss=https%3A%2F%2Fcatalog.example.test&state=a%26b",
        )
        .unwrap();
        let html = render_callback_html(&CallbackView {
            origin: "https://catalog.example.test",
            server_name: "Left4Addons Catalog",
            client_id: "desktop",
            client_display_name: None,
            callback_url: &url,
            outcome: CallbackOutcome::ApprovedPublic,
        });

        let marker = r#"id="callback" href=""#;
        let href = html
            .split(marker)
            .nth(1)
            .expect("callback anchor present")
            .split('"')
            .next()
            .unwrap();
        assert!(href.contains("code=secret_code_123"));
        assert!(href.contains("&amp;iss="));
        // The visible summary should only show the redirect destination without leaking the code query string.
        assert_eq!(html.matches("secret_code_123").count(), 1);
        assert!(html.contains("http://127.0.0.1:51687/callback"));
    }

    #[test]
    fn consent_page_adapts_to_public_only_and_token_only_configs() {
        let policy = PublicConfig::default().policy();
        let public_only = render_consent_html(&ConsentView {
            origin: "https://catalog.example.com",
            server_name: "Left4Addons Catalog",
            client_id: "desktop",
            client_display_name: Some("桌面客户端"),
            is_dynamic_client: true,
            redirect_uri: "http://127.0.0.1:51687/callback",
            scope: "catalog:read",
            form_id: "form_pub",
            authorize_action: "/mcp/oauth/authorize",
            public_policy: Some(&policy),
            allow_dedicated_token: false,
            error_message: None,
        });
        assert!(!public_only.contains(r#"name="token""#));
        assert!(!public_only.contains(r#"class="divider""#));
        assert!(public_only.contains(r#"class="btn btn-primary" name="action" value="public""#));
        assert!(public_only.contains("桌面客户端"));
        assert!(public_only.contains("动态注册"));

        let token_only = render_consent_html(&ConsentView {
            origin: "https://catalog.example.com",
            server_name: "Left4Addons Catalog",
            client_id: "desktop",
            client_display_name: None,
            is_dynamic_client: false,
            redirect_uri: "http://127.0.0.1:51687/callback",
            scope: "catalog:read",
            form_id: "form_tok",
            authorize_action: "/mcp/oauth/authorize",
            public_policy: None,
            allow_dedicated_token: true,
            error_message: None,
        });
        assert!(token_only.contains(r#"name="token""#));
        assert!(!token_only.contains(r#"value="public""#));
        assert!(!token_only.contains(r#"class="divider""#));
    }

    #[test]
    fn server_name_and_client_display_name_are_html_escaped_across_all_views() {
        let policy = PublicConfig::default().policy();
        let hostile_server = r#"Catalog <script>alert("x")</script> & 'Co'"#;
        let hostile_client = r#"<img src=x onerror=1> & "Client""#;

        let consent = render_consent_html(&ConsentView {
            origin: "https://catalog.example.com",
            server_name: hostile_server,
            client_id: "desktop",
            client_display_name: Some(hostile_client),
            is_dynamic_client: false,
            redirect_uri: "http://127.0.0.1:51687/callback",
            scope: "catalog:read",
            form_id: "form_xss",
            authorize_action: "/mcp/oauth/authorize",
            public_policy: Some(&policy),
            allow_dedicated_token: false,
            error_message: None,
        });
        assert!(!consent.contains("<script>"));
        assert!(!consent.contains("<img"));
        assert!(consent.contains("&lt;script&gt;"));
        assert!(consent.contains("&lt;img"));

        let url = Url::parse(
            "http://127.0.0.1:51687/callback?code=abc&iss=https%3A%2F%2Fcatalog.example.com",
        )
        .unwrap();
        let callback = render_callback_html(&CallbackView {
            origin: "https://catalog.example.com",
            server_name: hostile_server,
            client_id: "desktop",
            client_display_name: Some(hostile_client),
            callback_url: &url,
            outcome: CallbackOutcome::ApprovedPublic,
        });
        assert!(!callback.contains("<script>"));
        assert!(!callback.contains("<img"));
        assert!(callback.contains("&lt;script&gt;"));

        let err = render_error_html(&ErrorView {
            origin: "https://catalog.example.com",
            server_name: hostile_server,
            code: "invalid_request",
            title: "错误",
            message: "msg",
            retry_after_secs: None,
        });
        assert!(!err.contains("<script>"));
        assert!(err.contains("Catalog &lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; &#39;Co&#39; MCP OAuth"));
    }
}
