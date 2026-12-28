// Credential discovery and quota flow adapted from CodeZeno/Claude-Code-Usage-Monitor (MIT)
// https://github.com/CodeZeno/Claude-Code-Usage-Monitor/blob/main/src/poller/antigravity.rs

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};
use windows::Win32::System::Time::SystemTimeToFileTime;

use super::api::{build_agent, PollError};
use crate::core::diagnose;
use crate::core::models::{UsageData, UsageSection};

const ENDPOINTS: [&str; 2] = [
    "https://daily-cloudcode-pa.googleapis.com",
    "https://cloudcode-pa.googleapis.com",
];
const USER_AGENT: &str = "antigravity/cli/1.6.4";

#[derive(Clone, Deserialize)]
struct Token {
    access_token: String,
    refresh_token: Option<String>,
    expiry: Option<String>,
}

struct Session {
    token: Token,
    unified: bool,
    last_written: u64,
}

// Refreshed tokens stay in this process; the application's login remains untouched
struct RefreshedToken {
    source: String,
    token: Token,
    expires_at: SystemTime,
}

static REFRESHED_TOKEN: Mutex<Option<RefreshedToken>> = Mutex::new(None);

fn credential_target() -> (&'static str, bool) {
    let unified = dirs::home_dir()
        .is_some_and(|home| home.join(".gemini/antigravity-unified-session").exists());
    if unified {
        ("gemini:antigravity-unified", true)
    } else {
        ("gemini:antigravity", false)
    }
}

fn read_session() -> Result<Session, PollError> {
    let (target, unified) = credential_target();
    let target: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
    let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: target is NUL-terminated and credential is a live out-pointer
    unsafe {
        CredReadW(
            PCWSTR(target.as_ptr()),
            CRED_TYPE_GENERIC,
            0,
            &mut credential,
        )
        .map_err(|_| PollError::NoCredentials)?;
    }
    // SAFETY: CredReadW owns the blob until CredFree; the copy outlives that allocation
    let (bytes, last_written) = unsafe {
        let value = &*credential;
        let last_written = ((value.LastWritten.dwHighDateTime as u64) << 32)
            | value.LastWritten.dwLowDateTime as u64;
        let bytes = if value.CredentialBlobSize == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(value.CredentialBlob, value.CredentialBlobSize as usize)
                .to_vec()
        };
        CredFree(credential.cast());
        (bytes, last_written)
    };
    let text = if bytes.len() >= 2
        && bytes.len() % 2 == 0
        && bytes.iter().skip(1).step_by(2).all(|b| *b == 0)
    {
        String::from_utf16(
            &bytes
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        )
        .ok()
    } else {
        String::from_utf8(bytes).ok()
    }
    .ok_or(PollError::AuthRequired)?;
    #[derive(Deserialize)]
    struct StoredSession {
        token: Token,
    }
    let stored: StoredSession =
        serde_json::from_str(text.trim_end_matches('\0')).map_err(|_| PollError::AuthRequired)?;
    Ok(Session {
        token: stored.token,
        unified,
        last_written,
    })
}

pub(super) fn credential_snapshot() -> String {
    match read_session() {
        Ok(session) => format!("{}|{}", session.unified, session.last_written),
        Err(error) => format!("{error:?}"),
    }
}

pub(super) fn poll() -> Result<UsageData, PollError> {
    let mut session = read_session()?;
    let source = format!("{}|{}", session.unified, session.token.access_token);
    let mut expires_at = session.token.expiry.as_deref().and_then(parse_timestamp);
    if let Ok(cache) = REFRESHED_TOKEN.lock() {
        if let Some(cached) = cache.as_ref().filter(|cached| cached.source == source) {
            session.token = cached.token.clone();
            expires_at = Some(cached.expires_at);
        }
    }
    let expiring = session.token.access_token.is_empty()
        || expires_at.is_some_and(|expiry| expiry <= SystemTime::now() + Duration::from_secs(60));
    if expiring {
        refresh(&mut session, &source)?;
    }
    match fetch(&session) {
        Err(PollError::AuthRequired) if !expiring => {
            refresh(&mut session, &source)?;
            fetch(&session)
        }
        result => result,
    }
}

fn post(
    session: &Session,
    url: &str,
    body: serde_json::Value,
) -> Result<serde_json::Value, PollError> {
    let mut request = build_agent()?
        .post(url)
        .set(
            "Authorization",
            &format!("Bearer {}", session.token.access_token),
        )
        .set("User-Agent", USER_AGENT);
    if session.unified {
        request = request.set("X-Aicode-Account-Track", "consumer");
    }
    let response = request.send_json(body).map_err(http_error)?;
    response.into_json().map_err(|_| PollError::RequestFailed)
}

fn http_error(error: ureq::Error) -> PollError {
    match error {
        ureq::Error::Status(401 | 403, _) => PollError::AuthRequired,
        _ => PollError::RequestFailed,
    }
}

fn fetch(session: &Session) -> Result<UsageData, PollError> {
    let mut last_error = PollError::RequestFailed;
    for endpoint in ENDPOINTS {
        let result = (|| {
            let project = post(
                session,
                &format!("{endpoint}/v1internal:loadCodeAssist"),
                serde_json::json!({"metadata": {"ideType": "ANTIGRAVITY"}}),
            )?;
            let project = project["cloudaicompanionProject"]
                .as_str()
                .filter(|p| !p.is_empty())
                .ok_or(PollError::RequestFailed)?;
            let summary = post(
                session,
                &format!("{endpoint}/v1internal:retrieveUserQuotaSummary"),
                serde_json::json!({"project": project}),
            )?;
            let groups = summary["groups"]
                .as_array()
                .ok_or(PollError::RequestFailed)?;
            let mut usage = UsageData::default();
            let mut third_party = UsageData::default();
            for bucket in groups
                .iter()
                .filter_map(|g| g["buckets"].as_array())
                .flatten()
            {
                let section = match bucket["remainingFraction"]
                    .as_f64()
                    .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
                {
                    Some(remaining) => UsageSection {
                        percentage: (1.0 - remaining) * 100.0,
                        resets_at: bucket["resetTime"].as_str().and_then(parse_timestamp),
                    },
                    None => continue,
                };
                // Keep the Gemini and Claude/GPT pools separate and use their explicit windows
                match bucket["bucketId"].as_str() {
                    Some("gemini-5h") if bucket["window"].as_str() == Some("5h") => {
                        usage.session = Some(section)
                    }
                    Some("gemini-weekly") if bucket["window"].as_str() == Some("weekly") => {
                        usage.weekly = Some(section)
                    }
                    Some("3p-5h") if bucket["window"].as_str() == Some("5h") => {
                        third_party.session = Some(section)
                    }
                    Some("3p-weekly") if bucket["window"].as_str() == Some("weekly") => {
                        third_party.weekly = Some(section)
                    }
                    _ => {}
                }
            }
            if third_party.session.is_some() || third_party.weekly.is_some() {
                usage.third_party = Some(Box::new(third_party));
            }
            Ok(usage)
        })();
        match result {
            Ok(usage) => return Ok(usage),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

fn installed_oauth_clients() -> impl Iterator<Item = (String, String)> {
    let mut paths = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        paths.push(local.join("Programs/antigravity/resources/bin/language_server.exe"));
        paths.push(local.join("Programs/Antigravity IDE/resources/bin/language_server.exe"));
    }
    if let Some(home) = dirs::home_dir() {
        paths.push(home.join(".gemini/bin/agy.exe"));
    }
    if let Some(programs) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
        paths.push(programs.join("Antigravity/resources/bin/language_server.exe"));
    }
    let mut seen = std::collections::HashSet::new();
    // Scan the next installation only if the preceding clients were rejected
    paths
        .into_iter()
        .flat_map(|path| {
            let Ok(bytes) = std::fs::read(path) else {
                return Vec::new();
            };
            let mut ids = Vec::new();
            let mut secrets = Vec::new();
            for run in
                bytes.split(|b| !b.is_ascii_alphanumeric() && !matches!(*b, b'.' | b'_' | b'-'))
            {
                const SUFFIX: &[u8] = b".apps.googleusercontent.com";
                for (index, _) in run
                    .windows(SUFFIX.len())
                    .enumerate()
                    .filter(|(_, part)| *part == SUFFIX)
                {
                    for (hyphen, _) in run[..index].iter().enumerate().filter(|(_, b)| **b == b'-')
                    {
                        let mut start = hyphen;
                        while start > 0 && run[start - 1].is_ascii_digit() {
                            start -= 1;
                        }
                        if hyphen - start < 10 || !(20..=80).contains(&(index - hyphen - 1)) {
                            continue;
                        }
                        if let Ok(id) = std::str::from_utf8(&run[start..index + SUFFIX.len()]) {
                            if !ids.iter().any(|existing| existing == id) {
                                ids.push(id.to_string());
                            }
                        }
                    }
                }
                for (index, _) in run
                    .windows(7)
                    .enumerate()
                    .filter(|(_, part)| *part == b"GOCSPX-")
                {
                    if let Some(secret) = run
                        .get(index..index + 35)
                        .and_then(|s| std::str::from_utf8(s).ok())
                    {
                        if !secrets.iter().any(|existing| existing == secret) {
                            secrets.push(secret.to_string());
                        }
                    }
                }
            }
            let mut clients = Vec::new();
            for id in ids {
                for secret in &secrets {
                    clients.push((id.clone(), secret.clone()));
                }
            }
            clients
        })
        .filter(move |client| seen.insert(client.clone()))
}

fn refresh(session: &mut Session, source: &str) -> Result<(), PollError> {
    let refresh_token = session
        .token
        .refresh_token
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or(PollError::TokenExpired)?;
    for (client_id, client_secret) in installed_oauth_clients() {
        let result = build_agent()?
            .post("https://oauth2.googleapis.com/token")
            .send_form(&[
                ("client_id", client_id.as_str()),
                ("client_secret", client_secret.as_str()),
                ("refresh_token", refresh_token),
                ("grant_type", "refresh_token"),
            ]);
        let response = match result {
            Ok(response) => response,
            Err(ureq::Error::Status(code @ (400 | 401 | 403), response)) => {
                let body: serde_json::Value =
                    response.into_json().map_err(|_| PollError::RequestFailed)?;
                diagnose::log(format!(
                    "Gemini OAuth client candidate rejected: HTTP {code}"
                ));
                if matches!(
                    body["error"].as_str(),
                    Some("invalid_client" | "unauthorized_client" | "invalid_grant")
                ) {
                    continue;
                }
                if code == 401 || code == 403 {
                    return Err(PollError::TokenExpired);
                }
                return Err(PollError::RequestFailed);
            }
            Err(error) => return Err(http_error(error)),
        };
        let body: serde_json::Value = response.into_json().map_err(|_| PollError::RequestFailed)?;
        let token = body["access_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(PollError::RequestFailed)?;
        session.token.access_token = token.to_string();
        let expires = body["expires_in"]
            .as_u64()
            .filter(|seconds| *seconds > 0)
            .ok_or(PollError::RequestFailed)?;
        if let Ok(mut cache) = REFRESHED_TOKEN.lock() {
            *cache = Some(RefreshedToken {
                source: source.to_string(),
                token: session.token.clone(),
                expires_at: SystemTime::now()
                    .checked_add(Duration::from_secs(expires))
                    .ok_or(PollError::RequestFailed)?,
            });
        }
        diagnose::log(format!(
            "Gemini access token refreshed; lifetime={expires}s"
        ));
        return Ok(());
    }
    Err(PollError::TokenExpired)
}

fn parse_timestamp(value: &str) -> Option<SystemTime> {
    let (date, time) = value.split_once('T')?;
    let mut date = date.split('-').map(str::parse::<u16>);
    let year = date.next()?.ok()?;
    let month = date.next()?.ok()?;
    let day = date.next()?.ok()?;
    let zone_start = time.find(['Z', '+', '-'])?;
    let (clock, zone) = time.split_at(zone_start);
    let mut clock = clock.split(':');
    let hour = clock.next()?.parse().ok()?;
    let minute = clock.next()?.parse().ok()?;
    let second = clock.next()?.split('.').next()?.parse().ok()?;
    let offset = if zone == "Z" {
        0i128
    } else {
        let (hours, minutes) = zone[1..].split_once(':')?;
        let hours: i128 = hours.parse().ok()?;
        let minutes: i128 = minutes.parse().ok()?;
        if hours > 23 || minutes > 59 {
            return None;
        }
        (hours * 3600 + minutes * 60) * if zone.starts_with('-') { -1 } else { 1 }
    };
    let time = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDay: day,
        wHour: hour,
        wMinute: minute,
        wSecond: second,
        ..Default::default()
    };
    let mut file_time = FILETIME::default();
    // SAFETY: both pointers refer to initialized, correctly aligned stack values
    unsafe {
        SystemTimeToFileTime(&time, &mut file_time).ok()?;
    }
    let ticks = ((file_time.dwHighDateTime as u64) << 32) | file_time.dwLowDateTime as u64;
    let seconds = ticks as i128 / 10_000_000 - 11_644_473_600 - offset;
    UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(seconds).ok()?))
}
