//! Loopback authorization, account persistence and Responses with synthetic data.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use std::io::Write;
use std::net::TcpStream;

mod completion;

// Public RSA components and a signature over the fixed test claims below.
const MODULUS: &str = "uHAymAezGm9b0nXGjKDU71qOErDpPhl9D0N_BIcCnTCQZdfdgimGRoayDzEt2ePFNAhS9ioGShsoOQpSmzW4De4YS6ub1xbc4NGpSjeoWPZF3yBTGUq5kGUOq4D7Q-YUX6-Ojo2n4-IVM1zzgzZTdRJ81CMFq1Yw9AQ5sxuim-dM3nqOgOi0HjGhC0iVzaFEJxci0DotEWzty0-nFLb7XcFznsb9OGX-7UxDIt52j9T65E7uu061WkjVZ4KkRWrxlgTWB_-T77swxkzC7nfBtZwpZEEiSU-FNDfENeljCnUknX9KP7CQ__UnYaOtPxIeQIWRq0h6hq0q8v6r49kngQ";
const SIGNATURE: &str = "DEjqzaATOJWmFWq-moz0mola8CjX7OybSQ1AYtaGCjecftjRFsUR08WQ5bjyBqbYN6XVwARHhewLereBQ-AyinuDsvpBVqc5ACIQv6hEk105oAstSWZC819UnfAlrFrTcWC5pkXyytsCMCjMUh6QYI-DExCXdgeg--X3rOpMVqj96A4yu2CGApziea2JGIuOGbPwgQm1zjBpo0gE9s5KLTfoRxyDjSTkDc5ywPmXjlz2Ojew6Hk9ilzNGSUo61c9fZ3wMgG-skFJ2jv3Lo888ZyVoHFxA-LZQng7Xpvyi56v52vJKn3mB1b-jZz-583jJmy0sg4IAfJJkhlC-kuQ0Q";

fn identity() -> String {
    let header = br#"{"alg":"RS256","kid":"fixture"}"#;
    let claims = br#"{"iss":"https://auth.openai.com","sub":"sample","aud":"oaiapp_example","nonce":"fixture-nonce","exp":4102444800}"#;
    format!("{}.{}.{SIGNATURE}", B64.encode(header), B64.encode(claims))
}

fn reply(body: Value) -> Reply {
    Reply::status(200, "application/json", &body.to_string())
}
fn credentials() -> Value {
    json!({"id_token":identity(),"access_token":"first-synthetic","refresh_token":"renew-synthetic","token_type":"Bearer","expires_in":3600,"scope":"openid offline_access resource.invoke chatgpt.tokens.use.direct"})
}
fn grants(token: Value) -> Vec<Reply> {
    vec![
        reply(token),
        reply(json!({"keys":[{"kty":"RSA","kid":"fixture","alg":"RS256","n":MODULUS,"e":"AQAB"}]})),
        reply(
            json!({"models":[{"visibility":"list","slug":"example","display_name":"Example"},{"visibility":"hide","slug":"other","display_name":"Other"}]}),
        ),
    ]
}

fn browser(url: &str) -> Result<(), &'static str> {
    assert!(
        url.contains("client_id=dynamic_agent_client&") && url.contains("agent_name_hint=Axio")
    );
    assert!(
        url.contains("ext_agent_host_id=urn%3Auuid%3A")
            && url.contains("code_challenge_method=S256")
    );
    callback(url)
}

fn callback(url: &str) -> Result<(), &'static str> {
    callback_request(url);
    Ok(())
}

fn callback_request(url: &str) -> TcpStream {
    let field = |name: &str| {
        url.split_once('?')
            .unwrap()
            .1
            .split('&')
            .find_map(|p| {
                p.split_once('=')
                    .filter(|(key, _)| *key == name)
                    .map(|(_, v)| v)
            })
            .unwrap()
    };
    let redirect = field("redirect_uri")
        .replace("%3A", ":")
        .replace("%2F", "/");
    let addr = redirect
        .strip_prefix("http://")
        .unwrap()
        .strip_suffix("/auth/callback")
        .unwrap();
    assert!(addr.starts_with("127.0.0.1:"));
    let mut tcp = TcpStream::connect(addr).unwrap();
    write!(tcp,"GET /auth/callback?state={}&code=code%2Bvalue&client_id=oaiapp_example HTTP/1.1\r\nHost: {addr}\r\n\r\n",field("state")).unwrap();
    tcp
}

#[test]
fn chatgpt_login_refresh_once_and_sign_out_are_bound_to_one_registration() {
    let folder = Folder::new();
    let mut replies = grants(credentials());
    replies.extend([
        Reply::status(401,"application/json","{}"),
        reply(json!({"access_token":"second-synthetic","token_type":"Bearer","refresh_token":"rotated-synthetic","expires_in":3600})),
        Reply::stream(TEXT),
        reply(json!({"issuer":"https://auth.openai.com","revocation_endpoint":"https://auth.openai.com/api/accounts/oauth/revoke"})),
        Reply::status(200, "text/plain",""),
    ]);
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    let cancel = Cancel::new();
    let number = store.login(&runtime, &cancel, None, browser).unwrap();
    assert_eq!(number, 1);
    let restored = chatgpt::Store::fixture(folder.path(), &server.base());
    assert_eq!(
        restored.models().unwrap(),
        [("example".into(), "Example".into())]
    );
    assert!(restored.session("other").is_err());
    let session = restored.session("example").unwrap();
    assert!(Responses::chatgpt(session).endpoint(&server.url()).is_err());
    let mut provider = Responses::chatgpt(restored.session("example").unwrap());
    assert_eq!(
        ask(&runtime, &mut provider).outcome,
        Ok(()),
        "{:?}",
        provider.failure()
    );
    assert!(store.logout(&runtime, &cancel, None).unwrap());
    assert!(restored.session("example").is_err());
    assert_eq!(ask(&runtime, &mut provider).outcome, Err(Stop::Provider));
    let mut requests = Vec::new();
    for event in server.finish() {
        if let Event::Request(request) = event {
            requests.push(request)
        }
    }
    assert_eq!(requests.len(), 8);
    assert!(
        requests
            .iter()
            .all(|r| r.to_lowercase().contains("user-agent: axio/"))
    );
    assert!(
        requests[0].contains("code=code%2Bvalue")
            && requests[0].contains("client_id=oaiapp_example")
    );
    assert!(!requests[1].contains("synthetic"));
    assert!(requests[2].contains("Bearer first-synthetic"));
    assert!(
        requests[3].contains("Bearer first-synthetic")
            && !requests[3].contains("max_output_tokens")
    );
    assert!(
        requests[4].contains("refresh_token=renew-synthetic") && !requests[4].contains("scope=")
    );
    assert!(requests[5].contains("Bearer second-synthetic"));
    assert!(requests[7].contains("token=rotated-synthetic"));
    released(runtime);
}

#[test]
fn chatgpt_refuses_unsigned_or_ungranted_sign_in_without_replacing_a_session() {
    for change in ["signature", "scope"] {
        let folder = Folder::new();
        let mut bad = credentials();
        let mut replies = grants(credentials());
        if change == "scope" {
            bad["scope"] = json!("openid");
            replies.push(reply(bad));
        } else {
            bad["id_token"] = json!(format!("{}a", identity()));
            replies.extend(grants(bad).into_iter().take(2));
        }
        let server = Server::start(replies);
        let store = chatgpt::Store::fixture(folder.path(), &server.base());
        let runtime = Runtime::start(Config::default()).unwrap();
        store
            .login(&runtime, &Cancel::new(), None, browser)
            .unwrap();
        assert!(
            store
                .login(&runtime, &Cancel::new(), Some(0), browser)
                .is_err()
        );
        assert!(store.session("example").is_ok());
        assert_eq!(store.accounts().unwrap().len(), 1);
        released(runtime);
    }
}

#[test]
fn chatgpt_usage_limit_stops_without_a_retry_and_points_to_settings() {
    for http in [false, true] {
        let folder = Folder::new();
        let mut replies = grants(credentials());
        let code = "subscription_sharing_usage_limit_exceeded";
        replies.push(if http {
            Reply::status(
                429,
                "application/json",
                &json!({"error":{"code":code}}).to_string(),
            )
        } else {
            Reply::stream(
                format!(
                    "data: {}\n\n",
                    json!({"type":"error","code":code,"sequence_number":0})
                )
                .as_bytes(),
            )
        });
        let server = Server::start(replies);
        let store = chatgpt::Store::fixture(folder.path(), &server.base());
        let runtime = Runtime::start(Config::default()).unwrap();
        store
            .login(&runtime, &Cancel::new(), None, browser)
            .unwrap();
        let mut provider = Responses::chatgpt(store.session("example").unwrap()).retries(ONCE);
        assert_eq!(ask(&runtime, &mut provider).outcome, Err(Stop::Provider));
        assert!(
            provider
                .failure()
                .unwrap()
                .to_string()
                .contains("chatgpt.com/settings/usage")
        );
        released(runtime);
    }
}

#[test]
fn concurrent_chatgpt_sessions_rotate_expiring_credentials_once() {
    let folder = Folder::new();
    let mut seed = credentials();
    seed["expires_in"] = json!(10);
    let mut replies = grants(seed);
    replies.push(reply(json!({"access_token":"renewed-synthetic","token_type":"Bearer","refresh_token":"rotated-synthetic","expires_in":3600})));
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    store
        .login(&runtime, &Cancel::new(), None, browser)
        .unwrap();
    let sessions = [
        store.session("example").unwrap(),
        chatgpt::Store::fixture(folder.path(), &server.base())
            .session("example")
            .unwrap(),
    ];
    let ready = std::sync::Barrier::new(2);
    thread::scope(|scope| {
        for session in &sessions {
            scope.spawn(|| {
                ready.wait();
                let token = session.access(&runtime, &Cancel::new(), None).unwrap();
                assert!(token == "renewed-synthetic");
            });
        }
    });
    assert_eq!(
        server
            .finish()
            .iter()
            .filter(|e| matches!(e, Event::Request(_)))
            .count(),
        4
    );
    let path = folder.path().join("credentials/chatgpt.bin");
    let raw = fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("synthetic"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    fs::write(&path, &raw[..raw.len() - 1]).unwrap();
    assert!(store.accounts().is_err());
    assert_eq!(fs::metadata(&path).unwrap().len() as usize, raw.len() - 1);
    released(runtime);
}

#[test]
fn chatgpt_invalid_grant_clears_tokens_but_transient_errors_do_not() {
    let folder = Folder::new();
    let mut seed = credentials();
    seed["expires_in"] = json!(10);
    let mut replies = grants(seed);
    replies.extend([
        Reply::status(503, "application/json", "{}"),
        Reply::status(400, "application/json", r#"{"error":"invalid_grant"}"#),
    ]);
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    store
        .login(&runtime, &Cancel::new(), None, browser)
        .unwrap();
    let session = store.session("example").unwrap();
    assert!(session.access(&runtime, &Cancel::new(), None).is_err());
    assert!(store.accounts().unwrap()[0].active);
    assert!(session.access(&runtime, &Cancel::new(), None).is_err());
    assert!(!store.accounts().unwrap()[0].signed_in);
    assert!(store.session("example").is_err());
    released(runtime);
}

#[test]
fn chatgpt_cancellation_and_reauthorization_keep_the_registration_and_host() {
    let folder = Folder::new();
    let mut replies = grants(credentials());
    replies.extend(grants(credentials()));
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    let cancel = Cancel::new();
    let mut host = String::new();
    let mut state = String::new();
    let mut challenge = String::new();
    let field = |url: &str, name: &str| {
        url.split('&')
            .find(|s| s.starts_with(name))
            .unwrap()
            .to_owned()
    };
    assert!(
        store
            .login(&runtime, &cancel, None, |url| {
                host = field(url, "ext_agent_host_id=");
                state = field(url, "state=");
                challenge = field(url, "code_challenge=");
                cancel.cancel();
                Ok(())
            })
            .is_err()
    );
    assert!(store.accounts().unwrap().is_empty());
    store
        .login(&runtime, &Cancel::new(), None, |url| {
            assert!(url.contains(&host) && !url.contains(&state) && !url.contains(&challenge));
            browser(url)
        })
        .unwrap();
    let number = store
        .login(&runtime, &Cancel::new(), Some(1), |url| {
            assert!(
                url.contains("client_id=oaiapp_example&")
                    && !url.contains("agent_name_hint")
                    && url.contains(&host)
            );
            callback(url)
        })
        .unwrap();
    assert_eq!(number, 1);
    assert_eq!(store.accounts().unwrap().len(), 1);
    released(runtime);
}

#[test]
fn chatgpt_stops_after_a_second_unauthorized_response() {
    let folder = Folder::new();
    let mut replies = grants(credentials());
    replies.extend([
        Reply::status(401, "application/json", "{}"),
        reply(json!({"access_token":"second-synthetic","token_type":"Bearer","expires_in":3600})),
        Reply::status(401, "application/json", "{}"),
    ]);
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    store
        .login(&runtime, &Cancel::new(), None, browser)
        .unwrap();
    let mut provider = Responses::chatgpt(store.session("example").unwrap());
    assert_eq!(ask(&runtime, &mut provider).outcome, Err(Stop::Provider));
    assert_eq!(
        provider.failure(),
        Some(Failure::Status {
            status: 401,
            class: Class::Authentication
        })
    );
    assert_eq!(
        server
            .finish()
            .iter()
            .filter(|e| matches!(e, Event::Request(_)))
            .count(),
        6
    );
    released(runtime);
}

#[test]
fn chatgpt_sign_out_wins_over_a_browser_that_has_not_returned() {
    let folder = Folder::new();
    let mut replies = grants(credentials());
    replies.push(reply(json!({"issuer":"https://auth.openai.com","revocation_endpoint":"https://other.example/revoke"})));
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    let cancel = Cancel::new();
    store.login(&runtime, &cancel, None, browser).unwrap();
    let late = store.login(&runtime, &cancel, None, |url| {
        assert!(!store.logout(&runtime, &cancel, None).unwrap());
        callback(url)
    });
    assert!(late.is_err());
    assert!(!store.accounts().unwrap()[0].signed_in);
    released(runtime);
}

#[test]
fn chatgpt_refresh_cannot_silently_restore_lost_permission() {
    let folder = Folder::new();
    let mut seed = credentials();
    seed["expires_in"] = json!(1);
    let mut replies = grants(seed);
    replies.push(reply(json!({"access_token":"second-synthetic","token_type":"Bearer","refresh_token":"rotated-synthetic","expires_in":3600,"scope":"openid"})));
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    store
        .login(&runtime, &Cancel::new(), None, browser)
        .unwrap();
    let session = store.session("example").unwrap();
    assert!(session.access(&runtime, &Cancel::new(), None).is_err());
    assert!(!store.accounts().unwrap()[0].signed_in);
    released(runtime);
}

#[test]
fn chatgpt_edits_a_file_through_namespaced_tools_after_sign_in() {
    let folder = Folder::new();
    let work = Folder::new();
    fs::write(work.path().join("notes.txt"), "one\n").unwrap();
    let mut replies = grants(credentials());
    for fixture in [READ, EDIT, ANSWER] {
        let stream = std::str::from_utf8(fixture).unwrap().replace(
            r#""type":"function_call""#,
            r#""type":"function_call","namespace":"axio""#,
        );
        replies.push(Reply::stream(stream.as_bytes()));
    }
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    store
        .login(&runtime, &Cancel::new(), None, browser)
        .unwrap();
    let mut provider = Responses::chatgpt(store.session("example").unwrap());
    let mut files = Files::new(work.path()).unwrap();
    let (turn, _) = turn();
    let ended = turn.run_steps(
        "Change one to two in notes.txt.",
        &Files::tools(),
        4,
        |request, stream| provider.step(&runtime, request, stream),
        |batch| files.execute(batch),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
    assert_eq!(ended.steps, 3);
    assert_eq!(
        fs::read_to_string(work.path().join("notes.txt")).unwrap(),
        "two\n"
    );
    let mut steps = 0;
    for event in server.finish() {
        if let Event::Request(request) = event
            && request.starts_with("POST /v1/responses ")
        {
            let (headers, body) = split(&request);
            assert!(headers.contains("authorization: bearer first-synthetic"));
            let data: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(data["tools"][0]["name"], "axio");
            assert!(data.get("max_output_tokens").is_none());
            let calls: Vec<_> = data["input"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["type"] == "function_call")
                .collect();
            assert_eq!(calls.len(), steps);
            assert!(calls.iter().all(|call| call["namespace"] == "axio"));
            steps += 1;
        }
    }
    assert_eq!(steps, 3);
    released(runtime);
}

fn wait_for_marker(path: &Path) {
    let deadline = Instant::now() + BOUND;
    while !path.exists() {
        assert!(Instant::now() < deadline, "refresh peer did not arrive");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "runs inside two_chatgpt_processes_share_one_refresh"]
fn refresh_peer() {
    let Ok(port) = std::env::var("AXIO_TEST_PLAN_PORT") else {
        return;
    };
    let port = port.parse::<u16>().unwrap();
    let folder = std::env::current_dir().unwrap();
    let store = chatgpt::Store::fixture(&folder, &format!("http://127.0.0.1:{port}/v1"));
    let runtime = Runtime::start(Config::default()).unwrap();
    let session = store.session("example").unwrap();
    fs::write(folder.join("ready"), []).unwrap();
    wait_for_marker(&folder.join("go"));
    let token = session.access(&runtime, &Cancel::new(), None).unwrap();
    assert!(token == "renewed-synthetic");
    released(runtime);
}

#[test]
fn two_chatgpt_processes_share_one_refresh() {
    let folder = Folder::new();
    let mut seed = credentials();
    seed["expires_in"] = json!(10);
    let mut replies = grants(seed);
    replies.push(reply(json!({"access_token":"renewed-synthetic","token_type":"Bearer","refresh_token":"rotated-synthetic","expires_in":3600})));
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    store
        .login(&runtime, &Cancel::new(), None, browser)
        .unwrap();
    let session = store.session("example").unwrap();
    thread::scope(|scope| {
        let peer = scope.spawn(|| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "provider::tests::plan::refresh_peer",
                    "--ignored",
                    "--quiet",
                ])
                .current_dir(folder.path())
                .env("AXIO_TEST_PLAN_PORT", server.addr.port().to_string())
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap()
        });
        // Both processes opened their sessions before either may refresh.
        wait_for_marker(&folder.path().join("ready"));
        fs::write(folder.path().join("go"), []).unwrap();
        let token = session.access(&runtime, &Cancel::new(), None).unwrap();
        assert!(token == "renewed-synthetic");
        assert!(peer.join().unwrap().success());
    });
    let events = server.finish();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Request(_)))
            .count(),
        4
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Extra | Event::Failed(_)))
    );
    released(runtime);
}

#[test]
fn chatgpt_streams_survive_different_success_headers_without_resending() {
    let folder = Folder::new();
    let mut replies = grants(credentials());
    let heads = [
        (200, Some("application/json; charset=utf-8")),
        (200, Some("application/octet-stream")),
        (200, Some("text/plain")),
        (200, None),
        (201, Some("text/event-stream; charset=utf-8")),
    ];
    for (status, media) in heads {
        let mut body = if media.is_none() {
            b"\xef\xbb\xbf: ping\r\n\r\n".to_vec()
        } else {
            Vec::new()
        };
        body.extend_from_slice(TEXT);
        replies.push(Reply::stream(&body).stream_head(status, media));
    }
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    store
        .login(&runtime, &Cancel::new(), None, browser)
        .unwrap();
    let mut provider = Responses::chatgpt(store.session("example").unwrap());
    for (status, media) in heads {
        let end = ask(&runtime, &mut provider);
        assert_eq!(
            end.outcome,
            Ok(()),
            "{status} {media:?}: {:?}",
            provider.failure()
        );
        assert!(matches!(&end.items[..], [Item::Message { text }] if text == "Hello, world. 雪🌱"));
        assert_eq!(provider.attempts(), 1);
    }
    let events = server.finish();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Request(_)))
            .count(),
        3 + heads.len()
    );
    assert!(!events.iter().any(|e| matches!(e, Event::Extra)));
    released(runtime);
}

#[test]
fn chatgpt_reports_non_stream_success_without_exposing_headers_or_bodies() {
    let folder = Folder::new();
    let mut replies = grants(credentials());
    let cases = [
        (
            Reply::status(
                200,
                "application/json; private=fixture-private",
                r#"{"output_text":"fixture-private"}"#,
            ),
            "HTTP 200",
            "JSON",
        ),
        (
            Reply::status(200, "text/html", "<html>fixture-private</html>"),
            "HTTP 200",
            "HTML",
        ),
        (
            Reply::status(200, "application/fixture-private", "fixture-private"),
            "HTTP 200",
            "unknown",
        ),
        (
            Reply::stream(b"").stream_head(204, None),
            "HTTP 204",
            "empty",
        ),
        (
            Reply::stream(TEXT).stream_head(206, Some("text/event-stream")),
            "HTTP 206",
            "partial",
        ),
    ];
    let mut expected = Vec::new();
    for (reply, status, kind) in cases {
        replies.push(reply);
        expected.push((status, kind));
    }
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    store
        .login(&runtime, &Cancel::new(), None, browser)
        .unwrap();
    let mut provider = Responses::chatgpt(store.session("example").unwrap());
    for (status, kind) in expected {
        let end = ask(&runtime, &mut provider);
        assert_eq!(end.outcome, Err(Stop::Provider));
        assert!(end.items.is_empty());
        let failure = provider.failure().unwrap();
        assert!(!format!("{failure:?} {failure}").contains("fixture-private"));
        assert!(
            failure.to_string().contains(status) && failure.to_string().contains(kind),
            "{failure}"
        );
        assert_eq!(provider.attempts(), 1);
    }
    released(runtime);
}

#[test]
fn chatgpt_reads_plan_failures_inside_json_or_unlabelled_streams() {
    let folder = Folder::new();
    let mut replies = grants(credentials());
    let limit = "subscription_sharing_usage_limit_exceeded";
    replies.push(reply(
        json!({"error":{"code":limit,"message":"fixture-private"}}),
    ));
    replies.push(
        Reply::stream(
            format!(
                "data: {}\n\n",
                json!({"type":"error","code":limit,"sequence_number":0})
            )
            .as_bytes(),
        )
        .stream_head(200, None),
    );
    replies.push(Reply::status(200, "text/plain", "data: {}\n\n"));
    replies.push(reply(json!({"error":{"code":"subscription_sharing_unsupported_capability","message":"fixture-private"}})));
    let server = Server::start(replies);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    store
        .login(&runtime, &Cancel::new(), None, browser)
        .unwrap();
    let mut provider = Responses::chatgpt(store.session("example").unwrap());
    for expected in [PLAN_LIMIT, PLAN_LIMIT, Failure::Protocol] {
        assert_eq!(ask(&runtime, &mut provider).outcome, Err(Stop::Provider));
        assert_eq!(provider.failure(), Some(expected));
        assert_eq!(provider.attempts(), 1);
    }
    assert_eq!(ask(&runtime, &mut provider).outcome, Err(Stop::Provider));
    let message = provider.failure().unwrap().to_string();
    assert!(
        message.contains("unsupported") && !message.contains("fixture-private"),
        "{message}"
    );
    assert_eq!(provider.attempts(), 1);
    released(runtime);
}

#[test]
fn chatgpt_callback_clears_the_query_without_claiming_success() {
    use std::io::Read;
    let folder = Folder::new();
    let server = Server::start(grants(credentials()));
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut socket = None;
    store
        .login(&runtime, &Cancel::new(), None, |url| {
            socket = Some(callback_request(url));
            Ok(())
        })
        .unwrap();
    let mut socket = socket.unwrap();
    socket.set_read_timeout(Some(BOUND)).unwrap();
    let mut page = String::new();
    socket.read_to_string(&mut page).unwrap();
    let (header, body) = page.split_once("\r\n\r\n").unwrap();
    assert!(header.contains("Content-Type: text/html"));
    assert!(header.contains("Cache-Control: no-store"));
    assert!(header.contains("Referrer-Policy: no-referrer"));
    assert!(header.contains("Content-Security-Policy: default-src 'none'"));
    assert!(body.contains("history.replaceState") && body.contains("location.pathname"));
    assert!(body.contains("Return to Axio") && !body.contains("Signed in"));
    for private in ["code=", "code%2Bvalue", "state=", "oaiapp_example"] {
        assert!(!page.contains(private));
    }
    released(runtime);
}

#[test]
fn chatgpt_unlocks_once_for_the_picker_selection_and_repeated_turns() {
    let folder = Folder::new();
    let mut replies = grants(credentials());
    replies.extend([
        Reply::stream(TEXT),
        Reply::stream(TEXT),
        reply(json!({"issuer":"https://auth.openai.com","revocation_endpoint":"https://auth.openai.com/api/accounts/oauth/revoke"})),
        Reply::status(200, "text/plain",""),
    ]);
    let server = Server::start(replies);
    let open = || chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    let cancel = Cancel::new();
    open()
        .set_storage(chatgpt::Storage::System, &cancel)
        .unwrap();
    open().login(&runtime, &cancel, None, browser).unwrap();
    let picker = open();
    let selection = picker.clone();
    assert_eq!(picker.models().unwrap().len(), 1);

    // Simulate a credential store that permits just the first unlock.
    let file = folder.path().join("credentials/keys.json");
    let held = folder.path().join("held");
    fs::rename(&file, &held).unwrap();
    let other = open();
    assert!(other.accounts().is_err());
    let mut provider = Responses::chatgpt(selection.session("example").unwrap());
    for _ in 0..2 {
        assert_eq!(ask(&runtime, &mut provider).outcome, Ok(()));
    }

    // A new process can retry its failed unlock, then sign out. The first
    // process must see that change without contacting the provider again.
    fs::rename(&held, &file).unwrap();
    assert!(other.logout(&runtime, &cancel, None).unwrap());
    assert!(picker.models().unwrap().is_empty());
    assert_eq!(ask(&runtime, &mut provider).outcome, Err(Stop::Provider));
    released(runtime);
    assert_eq!(
        server
            .finish()
            .iter()
            .filter(|e| matches!(e, Event::Request(_)))
            .count(),
        7
    );
}

#[cfg(target_os = "macos")]
#[test]
fn chatgpt_file_storage_is_the_default_for_first_login_without_a_system_store() {
    use chatgpt::Storage;
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let server = Server::start(grants(credentials()));
    let open = || chatgpt::Store::fixture(folder.path(), &server.base());
    let dir = folder.path().join("credentials");
    let native = dir.join("keys.json");
    let private = dir.join("chatgpt.key");
    assert!(open().accounts().unwrap().is_empty());
    assert!(!dir.exists());
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    // The simulated system store cannot be read or replaced.
    fs::create_dir(&native).unwrap();
    let runtime = Runtime::start(Config::default()).unwrap();
    let cancel = Cancel::new();
    assert!(
        open()
            .login(&runtime, &cancel, Some(1), |_| panic!())
            .is_err()
    );
    assert!(!private.exists());
    assert!(!dir.join("chatgpt.bin").exists());
    let login = open().login(&runtime, &cancel, None, browser);
    released(runtime);
    assert_eq!(login, Ok(1));
    assert_eq!(open().storage().unwrap(), Storage::File);
    assert_eq!(
        fs::metadata(&private).unwrap().permissions().mode() & 0o777,
        0o600
    );
    for _ in 0..2 {
        assert!(open().session("example").is_ok());
    }
    assert!(native.is_dir());
    assert_eq!(
        server
            .finish()
            .iter()
            .filter(|event| matches!(event, Event::Request(_)))
            .count(),
        3
    );
}

#[cfg(target_os = "macos")]
#[test]
fn chatgpt_keychain_choice_before_first_login_keeps_unrelated_files() {
    use chatgpt::Storage;
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let open = || chatgpt::Store::fixture(folder.path(), "http://127.0.0.1:1/v1");
    let dir = folder.path().join("credentials");
    let private = dir.join("chatgpt.key");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(&private, b"unrelated").unwrap();
    open().set_storage(Storage::System, &Cancel::new()).unwrap();
    assert!(dir.join("chatgpt.bin").is_file());
    assert_eq!(open().storage().unwrap(), Storage::System);
    assert!(fs::read(&private).unwrap() == b"unrelated");
    open().set_storage(Storage::System, &Cancel::new()).unwrap();
    assert!(fs::read(&private).unwrap() == b"unrelated");
}

#[cfg(target_os = "macos")]
#[test]
fn chatgpt_invalid_account_number_does_not_initialize_a_store() {
    let folder = Folder::new();
    let store = chatgpt::Store::fixture(folder.path(), "http://127.0.0.1:1/v1");
    let runtime = Runtime::start(Config::default()).unwrap();
    let result = store.login(&runtime, &Cancel::new(), Some(1), |_| panic!());
    released(runtime);
    assert!(result.is_err());
    let dir = folder.path().join("credentials");
    for name in ["chatgpt.bin", "chatgpt.key", "keys.json"] {
        assert!(!dir.join(name).exists(), "unexpected {name}");
    }
}

#[test]
fn chatgpt_file_storage_preserves_existing_files_if_the_switch_cannot_finish() {
    use chatgpt::Storage;
    let folder = Folder::new();
    let open = || chatgpt::Store::fixture(folder.path(), "http://127.0.0.1:1/v1");
    let cancel = Cancel::new();
    open().set_storage(Storage::File, &cancel).unwrap();
    open().set_storage(Storage::System, &cancel).unwrap();
    let dir = folder.path().join("credentials");
    let snapshot = dir.join("chatgpt.bin");
    let before = fs::read(&snapshot).unwrap();
    let key = dir.join("chatgpt.key");
    let native = dir.join("keys.json");
    let held = folder.path().join("held");
    fs::rename(&native, &held).unwrap();
    assert!(open().set_storage(Storage::File, &cancel).is_err());
    assert!(!key.exists());
    assert!(fs::read(&snapshot).unwrap() == before);
    fs::rename(&held, &native).unwrap();

    fs::write(&key, b"existing file").unwrap();
    assert!(open().set_storage(Storage::File, &cancel).is_err());
    assert!(fs::read(&key).unwrap() == b"existing file");
    assert!(fs::read(&snapshot).unwrap() == before);
    assert!(open().accounts().is_ok());
}

#[test]
fn chatgpt_file_storage_survives_relaunch_and_preserves_login_and_rotation() {
    use chatgpt::Storage;
    let folder = Folder::new();
    let mut script = grants(credentials());
    script.extend([
        Reply::status(401, "application/json", "{}"),
        reply(json!({"access_token":"next-synthetic","refresh_token":"renewed-synthetic","token_type":"Bearer","expires_in":3600})),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
    ]);
    let server = Server::start(script);
    let open = || chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    let cancel = Cancel::new();
    open().set_storage(Storage::System, &cancel).unwrap();
    let orig = open();
    orig.login(&runtime, &cancel, None, browser).unwrap();
    let mut running = Responses::chatgpt(orig.session("example").unwrap());
    let dir = folder.path().join("credentials");
    let native = dir.join("keys.json");
    let held = folder.path().join("held");
    let snapshot = dir.join("chatgpt.bin");
    let private = dir.join("chatgpt.key");
    assert_eq!(open().storage().unwrap(), Storage::System);
    open().set_storage(Storage::File, &cancel).unwrap();
    assert!(private.is_file());
    fs::rename(&native, &held).unwrap();
    assert_eq!(open().storage().unwrap(), Storage::File);
    for _ in 0..2 {
        assert!(open().session("example").is_ok());
    }
    assert_eq!(ask(&runtime, &mut running).outcome, Ok(()));
    assert!(!String::from_utf8_lossy(&fs::read(&snapshot).unwrap()).contains("synthetic"));
    assert!(!native.exists());
    let before = fs::read(&snapshot).unwrap();
    open().set_storage(Storage::File, &cancel).unwrap();
    assert!(fs::read(&snapshot).unwrap() == before);
    fs::rename(&held, &native).unwrap();
    open().set_storage(Storage::System, &cancel).unwrap();
    assert!(!private.exists());
    assert_eq!(open().storage().unwrap(), Storage::System);
    let mut again = Responses::chatgpt(open().session("example").unwrap());
    assert_eq!(ask(&runtime, &mut again).outcome, Ok(()));
    released(runtime);
    let last = server
        .finish()
        .into_iter()
        .filter_map(|e| match e {
            Event::Request(request) => Some(request),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert!(last.contains("Bearer next-synthetic"));
}

#[cfg(unix)]
#[test]
fn chatgpt_file_storage_refuses_damaged_missing_linked_or_exposed_keys() {
    use chatgpt::Storage;
    use std::os::unix::fs::{PermissionsExt, symlink};
    let folder = Folder::new();
    let open = || chatgpt::Store::fixture(folder.path(), "http://127.0.0.1:1/v1");
    let cancel = Cancel::new();
    open().set_storage(Storage::File, &cancel).unwrap();
    let dir = folder.path().join("credentials");
    let snapshot = dir.join("chatgpt.bin");
    let before = fs::read(&snapshot).unwrap();
    let key = dir.join("chatgpt.key");
    assert_eq!(
        fs::metadata(&key).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!dir.join("keys.json").exists());
    let refused = || {
        assert!(open().accounts().is_err());
        assert!(open().set_storage(Storage::System, &cancel).is_err());
        assert!(!dir.join("keys.json").exists());
        assert!(fs::read(&snapshot).unwrap() == before);
    };
    fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
    refused();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    let held = folder.path().join("held");
    fs::rename(&key, &held).unwrap();
    refused();
    symlink(&held, &key).unwrap();
    refused();
    fs::remove_file(&key).unwrap();
    fs::rename(&held, &key).unwrap();
    fs::write(&key, [0; 32]).unwrap();
    refused();
}
