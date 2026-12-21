//! Pure-Rust URL fetch + HTML-to-Markdown extractor for web clips.

use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::time::Duration;

use crate::ApiError;

const FETCH_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_CLIP_BYTES: usize = 5 * 1024 * 1024;
const MAX_HTML_DEPTH: usize = 64;
const STRIP_TAGS: &[&str] = &[
    "script", "style", "noscript", "svg", "nav", "footer", "header",
];

/// Title and Markdown body extracted from an HTML page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClippedPage {
    pub(crate) title: String,
    pub(crate) markdown: String,
}

/// Require `http://` or `https://` with a non-empty host. Local test servers are allowed.
pub(crate) fn validate_http_url(raw: &str) -> Result<String, String> {
    let url = raw.trim();
    let rest = if let Some(rest) = strip_scheme(url, "https://") {
        rest
    } else if let Some(rest) = strip_scheme(url, "http://") {
        rest
    } else {
        return Err("url must start with http:// or https://".to_string());
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        return Err("url is missing a host".to_string());
    }
    Ok(url.to_string())
}

/// Reject loopback, private, link-local, CGNAT, and metadata targets unless tests opt in.
pub(crate) fn assert_public_clip_url(raw: &str, allow_loopback: bool) -> Result<(), String> {
    let parsed = reqwest::Url::parse(raw).map_err(|err| format!("invalid url: {err}"))?;
    assert_url_target_allowed(&parsed, allow_loopback)
}

pub(crate) fn assert_url_target_allowed(
    url: &reqwest::Url,
    allow_loopback: bool,
) -> Result<(), String> {
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err("url must start with http:// or https://".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("url must not include credentials".to_string());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "url is missing a host".to_string())?;
    if is_blocked_hostname(host) && !(allow_loopback && is_loopback_hostname(host)) {
        return Err("url targets a private or metadata host".to_string());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return assert_ip_allowed(ip, allow_loopback);
    }
    let port = url.port_or_known_default().unwrap_or(80);
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|err| format!("failed to resolve {host}: {err}"))?;
    let mut resolved = false;
    for addr in addrs {
        resolved = true;
        assert_ip_allowed(addr.ip(), allow_loopback)?;
    }
    if !resolved {
        return Err(format!("failed to resolve {host}"));
    }
    Ok(())
}

fn is_loopback_hostname(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
}

fn is_blocked_hostname(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    matches!(
        host.as_str(),
        "localhost"
            | "metadata.google.internal"
            | "metadata.google.com"
            | "metadata"
            | "instance-data"
    )
}

fn assert_ip_allowed(ip: IpAddr, allow_loopback: bool) -> Result<(), String> {
    let ip = normalize_ip(ip);
    if is_loopback_ip(ip) {
        if allow_loopback {
            return Ok(());
        }
        return Err("url targets a loopback address".to_string());
    }
    if is_non_public_ip(ip) {
        return Err("url targets a private or local address".to_string());
    }
    Ok(())
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        other => other,
    }
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || is_cgnat(v4)
                || v4.octets()[0] == 0
        }
        IpAddr::V6(v6) => {
            v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6.is_unspecified()
                || v6.is_multicast()
        }
    }
}

fn is_cgnat(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 100 && (64..128).contains(&octets[1])
}

pub(crate) fn today_utc() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

pub(crate) async fn fetch_html(client: &reqwest::Client, url: &str) -> Result<String, ApiError> {
    let response = client
        .get(url)
        .header("accept", "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8")
        .timeout(FETCH_TIMEOUT)
        .send()
        .await
        .map_err(|err| clip_fetch_error(url, &err))?;
    if !response.status().is_success() {
        return Err(ApiError::bad_gateway(
            "clip_upstream",
            format!("HTTP {} fetching {url}", response.status()),
        ));
    }
    if let Some(len) = response.content_length() {
        if len as usize > MAX_CLIP_BYTES {
            return Err(ApiError::bad_request("response exceeds 5 MB limit"));
        }
    }
    let mut bytes = Vec::new();
    let mut response = response;
    while let Some(chunk) = response.chunk().await.map_err(|err| {
        ApiError::bad_gateway("clip_unreachable", format!("failed to read {url}: {err}"))
    })? {
        if bytes.len().saturating_add(chunk.len()) > MAX_CLIP_BYTES {
            return Err(ApiError::bad_request("response exceeds 5 MB limit"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Extract a readable Markdown note from HTML, prepended with a source blockquote.
pub(crate) fn html_to_note(html: &str, source_url: &str, clipped_date: &str) -> ClippedPage {
    let title = extract_title(html).unwrap_or_else(|| fallback_title(source_url));
    let stripped = strip_blocks(html, STRIP_TAGS);
    let content = extract_content(&stripped);
    let markdown = html_to_markdown(&content);
    let body = format!("> Source: {source_url}\n> Clipped: {clipped_date}\n\n{markdown}");
    ClippedPage {
        title,
        markdown: body,
    }
}

fn clip_fetch_error(url: &str, err: &reqwest::Error) -> ApiError {
    let message = err.to_string();
    if message.contains("loopback")
        || message.contains("private or local")
        || message.contains("metadata")
        || message.contains("credentials")
    {
        return ApiError::bad_request(format!("blocked clip redirect for {url}: {message}"));
    }
    ApiError::bad_gateway("clip_unreachable", format!("failed to fetch {url}: {err}"))
}

fn strip_scheme<'a>(url: &'a str, scheme: &str) -> Option<&'a str> {
    url.get(..scheme.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(scheme))
        .map(|_| &url[scheme.len()..])
}

fn fallback_title(url: &str) -> String {
    let rest = strip_scheme(url, "https://")
        .or_else(|| strip_scheme(url, "http://"))
        .unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest).trim();
    if host.is_empty() {
        "Untitled clip".to_string()
    } else {
        host.to_string()
    }
}

fn extract_title(html: &str) -> Option<String> {
    if let Some(title) = inner_of(html, "title") {
        let cleaned = sanitize_title(&title);
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    if let Some(title) = meta_content(html, "og:title") {
        let cleaned = sanitize_title(&title);
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    if let Some(title) = inner_of(html, "h1") {
        let cleaned = sanitize_title(&strip_tags(&title));
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    None
}

fn sanitize_title(raw: &str) -> String {
    let decoded = decode_entities(raw);
    let cleaned: String = decoded
        .chars()
        .filter(|ch| *ch != '\n' && *ch != '\r' && *ch != '\0')
        .collect();
    collapse_ws(cleaned.trim())
}

fn extract_content(html: &str) -> String {
    if let Some(article) = inner_of(html, "article") {
        return article;
    }
    if let Some(main) = inner_of(html, "main") {
        return main;
    }
    if let Some(body) = inner_of(html, "body") {
        return body;
    }
    html.to_string()
}

fn html_to_markdown(html: &str) -> String {
    let mut out = String::new();
    let mut index = 0;
    let chars: Vec<char> = html.chars().collect();
    convert_nodes(&chars, &mut index, &mut out, ConvertMode::Block, 0);
    collapse_blank_lines(&out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConvertMode {
    Block,
    Inline,
    Pre,
}

fn convert_nodes(
    chars: &[char],
    index: &mut usize,
    out: &mut String,
    mode: ConvertMode,
    depth: usize,
) {
    while *index < chars.len() {
        if chars[*index] == '<' {
            if looks_like_end_tag(chars, *index) {
                return;
            }
            if let Some(comment_end) = skip_comment(chars, *index) {
                *index = comment_end;
                continue;
            }
            let Some(tag) = read_start_tag(chars, index) else {
                *index += 1;
                continue;
            };
            if tag.self_closing || is_void(&tag.name) {
                emit_void(&tag, out, mode);
                continue;
            }
            if tag.name == "script"
                || tag.name == "style"
                || tag.name == "noscript"
                || tag.name == "svg"
                || tag.name == "nav"
                || tag.name == "footer"
                || tag.name == "header"
            {
                skip_until_end(chars, index, &tag.name);
                continue;
            }
            if depth >= MAX_HTML_DEPTH {
                skip_until_end(chars, index, &tag.name);
                continue;
            }
            convert_element(chars, index, out, mode, &tag, depth);
        } else if mode == ConvertMode::Pre {
            out.push(chars[*index]);
            *index += 1;
        } else {
            let start = *index;
            while *index < chars.len() && chars[*index] != '<' {
                *index += 1;
            }
            let raw: String = chars[start..*index].iter().collect();
            let decoded = decode_entities(&raw);
            if mode == ConvertMode::Inline {
                out.push_str(&decoded);
            } else {
                push_collapsed_text(out, &decoded);
            }
        }
    }
}

struct StartTag {
    name: String,
    attrs: Vec<(String, String)>,
    self_closing: bool,
}

fn convert_element(
    chars: &[char],
    index: &mut usize,
    out: &mut String,
    mode: ConvertMode,
    tag: &StartTag,
    depth: usize,
) {
    let nested = depth + 1;
    match tag.name.as_str() {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = tag.name.as_bytes()[1] - b'0';
            ensure_blank_line(out);
            for _ in 0..level {
                out.push('#');
            }
            out.push(' ');
            convert_nodes(chars, index, out, ConvertMode::Inline, nested);
            consume_end_tag(chars, index, &tag.name);
            push_newline(out);
            push_newline(out);
        }
        "p" | "div" | "section" | "article" | "main" | "blockquote" => {
            ensure_blank_line(out);
            convert_nodes(chars, index, out, ConvertMode::Block, nested);
            consume_end_tag(chars, index, &tag.name);
            ensure_blank_line(out);
        }
        "br" => {
            push_newline(out);
            consume_end_tag(chars, index, &tag.name);
        }
        "li" => {
            ensure_newline(out);
            out.push_str("- ");
            convert_nodes(chars, index, out, ConvertMode::Inline, nested);
            consume_end_tag(chars, index, &tag.name);
            push_newline(out);
        }
        "ul" | "ol" => {
            ensure_blank_line(out);
            convert_nodes(chars, index, out, ConvertMode::Block, nested);
            consume_end_tag(chars, index, &tag.name);
            ensure_blank_line(out);
        }
        "pre" => {
            ensure_blank_line(out);
            out.push_str("```\n");
            let mut inner = String::new();
            convert_nodes(chars, index, &mut inner, ConvertMode::Pre, nested);
            consume_end_tag(chars, index, &tag.name);
            let code = strip_wrapping_code_tag(&inner);
            out.push_str(code.trim_matches('\n'));
            out.push('\n');
            out.push_str("```\n");
            push_newline(out);
        }
        "code" if mode != ConvertMode::Pre => {
            out.push('`');
            convert_nodes(chars, index, out, ConvertMode::Inline, nested);
            consume_end_tag(chars, index, &tag.name);
            out.push('`');
        }
        "a" => {
            let href = attr(&tag.attrs, "href").unwrap_or_default();
            let mut text = String::new();
            convert_nodes(chars, index, &mut text, ConvertMode::Inline, nested);
            consume_end_tag(chars, index, &tag.name);
            let text = collapse_ws(text.trim());
            if href.is_empty() {
                out.push_str(&text);
            } else if text.is_empty() {
                out.push_str(&format!("<{href}>"));
            } else {
                out.push_str(&format!("[{text}]({href})"));
            }
        }
        _ => {
            convert_nodes(chars, index, out, mode, nested);
            consume_end_tag(chars, index, &tag.name);
        }
    }
}

fn emit_void(tag: &StartTag, out: &mut String, mode: ConvertMode) {
    match tag.name.as_str() {
        "br" => push_newline(out),
        "hr" => {
            ensure_blank_line(out);
            out.push_str("---\n");
            push_newline(out);
        }
        "img" => {
            let alt = attr(&tag.attrs, "alt").unwrap_or_default();
            let src = attr(&tag.attrs, "src").unwrap_or_default();
            if !src.is_empty() {
                if mode != ConvertMode::Inline {
                    ensure_newline(out);
                }
                out.push_str(&format!("![{alt}]({src})"));
            }
        }
        _ => {}
    }
}

fn strip_wrapping_code_tag(inner: &str) -> String {
    let trimmed = inner.trim();
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("<code") {
        let Some(gt) = rest.find('>') else {
            return decode_entities(trimmed);
        };
        let start = "<code".len() + gt + 1;
        let body = if let Some(end) = lower.rfind("</code>") {
            &trimmed[start..end]
        } else {
            &trimmed[start..]
        };
        return decode_entities(body);
    }
    decode_entities(trimmed)
}

fn looks_like_end_tag(chars: &[char], index: usize) -> bool {
    index + 1 < chars.len() && chars[index] == '<' && chars[index + 1] == '/'
}

fn skip_comment(chars: &[char], index: usize) -> Option<usize> {
    if index + 3 >= chars.len() {
        return None;
    }
    if chars[index] != '<'
        || chars[index + 1] != '!'
        || chars[index + 2] != '-'
        || chars[index + 3] != '-'
    {
        return None;
    }
    let mut i = index + 4;
    while i + 2 < chars.len() {
        if chars[i] == '-' && chars[i + 1] == '-' && chars[i + 2] == '>' {
            return Some(i + 3);
        }
        i += 1;
    }
    Some(chars.len())
}

fn read_start_tag(chars: &[char], index: &mut usize) -> Option<StartTag> {
    if *index >= chars.len() || chars[*index] != '<' {
        return None;
    }
    let mut i = *index + 1;
    if i < chars.len() && (chars[i] == '/' || chars[i] == '!' || chars[i] == '?') {
        skip_tag(chars, index);
        return None;
    }
    let name_start = i;
    while i < chars.len() && is_tag_name_char(chars[i]) {
        i += 1;
    }
    if i == name_start {
        *index += 1;
        return None;
    }
    let name: String = chars[name_start..i]
        .iter()
        .collect::<String>()
        .to_ascii_lowercase();
    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        if chars[i] == '>' {
            i += 1;
            break;
        }
        if chars[i] == '/' && i + 1 < chars.len() && chars[i + 1] == '>' {
            self_closing = true;
            i += 2;
            break;
        }
        let attr_start = i;
        while i < chars.len() && is_attr_name_char(chars[i]) {
            i += 1;
        }
        if i == attr_start {
            i += 1;
            continue;
        }
        let attr_name: String = chars[attr_start..i]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < chars.len() && chars[i] == '=' {
            i += 1;
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                let quote = chars[i];
                i += 1;
                let vstart = i;
                while i < chars.len() && chars[i] != quote {
                    i += 1;
                }
                value = chars[vstart..i].iter().collect();
                if i < chars.len() {
                    i += 1;
                }
            } else {
                let vstart = i;
                while i < chars.len()
                    && !chars[i].is_whitespace()
                    && chars[i] != '>'
                    && chars[i] != '/'
                {
                    i += 1;
                }
                value = chars[vstart..i].iter().collect();
            }
        }
        attrs.push((attr_name, decode_entities(&value)));
    }
    *index = i;
    Some(StartTag {
        name,
        attrs,
        self_closing,
    })
}

fn skip_tag(chars: &[char], index: &mut usize) {
    while *index < chars.len() && chars[*index] != '>' {
        *index += 1;
    }
    if *index < chars.len() {
        *index += 1;
    }
}

fn consume_end_tag(chars: &[char], index: &mut usize, name: &str) {
    skip_ws(chars, index);
    if *index + 1 >= chars.len() || chars[*index] != '<' || chars[*index + 1] != '/' {
        return;
    }
    let mut i = *index + 2;
    skip_ws_idx(chars, &mut i);
    let start = i;
    while i < chars.len() && is_tag_name_char(chars[i]) {
        i += 1;
    }
    let found: String = chars[start..i]
        .iter()
        .collect::<String>()
        .to_ascii_lowercase();
    if found == name {
        while i < chars.len() && chars[i] != '>' {
            i += 1;
        }
        if i < chars.len() {
            i += 1;
        }
        *index = i;
    }
}

fn skip_until_end(chars: &[char], index: &mut usize, name: &str) -> usize {
    let mut depth = 1u32;
    let mut content_end = *index;
    while *index < chars.len() && depth > 0 {
        if chars[*index] != '<' {
            *index += 1;
            continue;
        }
        if looks_like_end_tag(chars, *index) {
            let tag_start = *index;
            let mut i = *index + 2;
            skip_ws_idx(chars, &mut i);
            let start = i;
            while i < chars.len() && is_tag_name_char(chars[i]) {
                i += 1;
            }
            let found: String = chars[start..i]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase();
            while i < chars.len() && chars[i] != '>' {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            if found == name {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    content_end = tag_start;
                }
            }
            *index = i;
            continue;
        }
        if let Some(end) = skip_comment(chars, *index) {
            *index = end;
            continue;
        }
        let saved = *index;
        if let Some(tag) = read_start_tag(chars, index) {
            if tag.name == name && !tag.self_closing && !is_void(&tag.name) {
                depth += 1;
            }
        } else if *index == saved {
            *index += 1;
        }
    }
    content_end
}

fn inner_of(html: &str, tag: &str) -> Option<String> {
    let chars: Vec<char> = html.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '<' {
            index += 1;
            continue;
        }
        if looks_like_end_tag(&chars, index) {
            skip_tag(&chars, &mut index);
            continue;
        }
        if let Some(end) = skip_comment(&chars, index) {
            index = end;
            continue;
        }
        let saved = index;
        if let Some(found) = read_start_tag(&chars, &mut index) {
            if found.name == tag {
                let start = index;
                let end = skip_until_end(&chars, &mut index, tag);
                let end = end.min(chars.len()).max(start);
                return Some(chars[start..end].iter().collect());
            }
        } else if index == saved {
            index += 1;
        }
    }
    None
}

fn meta_content(html: &str, key: &str) -> Option<String> {
    let chars: Vec<char> = html.chars().collect();
    let mut index = 0;
    let key = key.to_ascii_lowercase();
    while index < chars.len() {
        if chars[index] != '<' {
            index += 1;
            continue;
        }
        let saved = index;
        if let Some(tag) = read_start_tag(&chars, &mut index) {
            if tag.name == "meta" {
                let property = attr(&tag.attrs, "property")
                    .or_else(|| attr(&tag.attrs, "name"))
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if property == key {
                    return attr(&tag.attrs, "content");
                }
            }
        } else if index == saved {
            index += 1;
        }
    }
    None
}

fn strip_blocks(html: &str, tags: &[&str]) -> String {
    let chars: Vec<char> = html.chars().collect();
    let mut index = 0;
    let mut out = String::new();
    while index < chars.len() {
        if chars[index] != '<' {
            out.push(chars[index]);
            index += 1;
            continue;
        }
        if let Some(end) = skip_comment(&chars, index) {
            index = end;
            continue;
        }
        let saved = index;
        if looks_like_end_tag(&chars, index) {
            let mut probe = index;
            skip_tag(&chars, &mut probe);
            let snippet: String = chars[index..probe]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase();
            if tags
                .iter()
                .any(|tag| snippet.starts_with(&format!("</{tag}")))
            {
                index = probe;
                continue;
            }
            out.extend(chars[index..probe].iter());
            index = probe;
            continue;
        }
        if let Some(tag) = read_start_tag(&chars, &mut index) {
            if tags.iter().any(|name| *name == tag.name) {
                if !tag.self_closing && !is_void(&tag.name) {
                    skip_until_end(&chars, &mut index, &tag.name);
                }
                continue;
            }
            out.extend(chars[saved..index].iter());
        } else if index == saved {
            out.push(chars[index]);
            index += 1;
        }
    }
    out
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = html.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '<' {
            skip_tag(&chars, &mut index);
        } else {
            out.push(chars[index]);
            index += 1;
        }
    }
    out
}

fn attr(attrs: &[(String, String)], name: &str) -> Option<String> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

fn is_void(name: &str) -> bool {
    matches!(
        name,
        "br" | "hr"
            | "img"
            | "meta"
            | "input"
            | "link"
            | "area"
            | "base"
            | "col"
            | "embed"
            | "source"
            | "track"
            | "wbr"
    )
}

fn is_tag_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '-'
}

fn is_attr_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '-' | ':' | '_')
}

fn skip_ws(chars: &[char], index: &mut usize) {
    skip_ws_idx(chars, index);
}

fn skip_ws_idx(chars: &[char], index: &mut usize) {
    while *index < chars.len() && chars[*index].is_whitespace() {
        *index += 1;
    }
}

fn ensure_blank_line(out: &mut String) {
    if out.is_empty() {
        return;
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.ends_with("\n\n") {
        out.push('\n');
    }
}

fn ensure_newline(out: &mut String) {
    if out.is_empty() || out.ends_with('\n') {
        return;
    }
    out.push('\n');
}

fn push_newline(out: &mut String) {
    if !out.ends_with('\n') {
        out.push('\n');
    }
}

fn push_collapsed_text(out: &mut String, text: &str) {
    let collapsed = collapse_ws(text);
    if collapsed.is_empty() {
        return;
    }
    if collapsed.chars().all(char::is_whitespace) {
        return;
    }
    if !out.is_empty()
        && !out.ends_with(['\n', ' ', '\t'])
        && !collapsed
            .starts_with(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '.' | ';' | ':'))
    {
        out.push(' ');
    }
    out.push_str(collapsed.trim_matches('\n'));
}

fn collapse_ws(text: &str) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' || ch == '\t' || ch == ' ' || ch == '\u{a0}' {
            if !prev_space && !out.is_empty() {
                out.push(' ');
            }
            prev_space = true;
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::new();
    let mut blank_run = 0u8;
    for line in text.lines() {
        let trimmed = line.trim_end();
        if trimmed.trim().is_empty() {
            blank_run = blank_run.saturating_add(1);
            if blank_run <= 2 {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            out.push_str(trimmed.trim_start());
            out.push('\n');
        }
    }
    out.trim().to_string()
}

fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        if let Some(stripped) = rest.strip_prefix('&') {
            if let Some((ch, consumed)) = parse_entity(stripped) {
                out.push(ch);
                rest = &stripped[consumed..];
                continue;
            }
        }
        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            out.push(ch);
            rest = chars.as_str();
        }
    }
    out
}

fn parse_entity(rest: &str) -> Option<(char, usize)> {
    if let Some(hex) = rest.strip_prefix('#') {
        let (digits, radix, prefix) = if let Some(hex) = hex.strip_prefix(['x', 'X']) {
            (hex, 16, 2usize)
        } else {
            (hex, 10, 1usize)
        };
        let end = digits.find(';')?;
        let value = u32::from_str_radix(&digits[..end], radix).ok()?;
        let ch = char::from_u32(value)?;
        return Some((ch, prefix + end + 1));
    }
    let end = rest.find(';')?;
    let name = &rest[..end];
    let ch = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => return None,
    };
    Some((ch, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<html>
<head>
<title>UAV Energy Paper</title>
<meta property="og:title" content="OG UAV">
<script>evil()</script>
<style>.x{color:red}</style>
</head>
<body>
<nav>Home nav</nav>
<header>Site header</header>
<article>
<h1>UAV Energy Paper</h1>
<p>Trajectory optimization for drones &amp; energy.</p>
<pre><code>fn main() {}</code></pre>
<p>See <a href="https://example.com/uav">the paper</a>.</p>
<ul><li>one</li><li>two</li></ul>
</article>
<footer>copyright 1999</footer>
</body>
</html>"#;

    #[test]
    fn strips_chrome_and_keeps_article_markdown() {
        let page = html_to_note(SAMPLE, "http://127.0.0.1:9/paper", "2026-12-15");
        assert_eq!(page.title, "UAV Energy Paper");
        assert!(page.markdown.contains("> Source: http://127.0.0.1:9/paper"));
        assert!(page.markdown.contains("> Clipped: 2026-12-15"));
        assert!(page.markdown.contains("# UAV Energy Paper"));
        assert!(page.markdown.contains("Trajectory optimization"));
        assert!(page.markdown.contains("```"));
        assert!(page.markdown.contains("fn main() {}"));
        assert!(page
            .markdown
            .contains("[the paper](https://example.com/uav)"));
        assert!(page.markdown.contains("- one"));
        assert!(!page.markdown.contains("evil()"));
        assert!(!page.markdown.contains("Home nav"));
        assert!(!page.markdown.contains("copyright 1999"));
        assert!(!page.markdown.contains("Site header"));
        assert!(!page.markdown.contains("&amp;"));
        assert!(page.markdown.contains("drones & energy"));
    }

    #[test]
    fn validate_http_url_allows_loopback() {
        assert!(validate_http_url("http://127.0.0.1:7788/x").is_ok());
        assert!(validate_http_url("https://example.com").is_ok());
        assert!(validate_http_url("ftp://example.com").is_err());
        assert!(validate_http_url("http://").is_err());
    }

    #[test]
    fn ssrf_guard_rejects_private_and_loopback_literals() {
        assert!(assert_public_clip_url("http://127.0.0.1/x", false).is_err());
        assert!(assert_public_clip_url("http://[::1]/", false).is_err());
        assert!(assert_public_clip_url("http://10.0.0.1/", false).is_err());
        assert!(assert_public_clip_url("http://192.168.1.1/", false).is_err());
        assert!(assert_public_clip_url("http://169.254.169.254/", false).is_err());
        assert!(assert_public_clip_url("http://100.64.0.1/", false).is_err());
        assert!(assert_public_clip_url("http://172.16.0.9/", false).is_err());
        assert!(assert_public_clip_url("http://8.8.8.8/", false).is_ok());
        assert!(assert_public_clip_url("http://127.0.0.1/x", true).is_ok());
        assert!(assert_public_clip_url("http://10.0.0.1/", true).is_err());
        assert!(assert_public_clip_url("http://user:pass@example.com/", false).is_err());
    }

    #[test]
    fn decodes_numeric_and_named_entities() {
        assert_eq!(decode_entities("&lt;a&gt;&#39;&nbsp;x&#x26;"), "<a>' x&");
    }
}
